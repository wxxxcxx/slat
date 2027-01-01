use super::super::{ContainerNode, ContainerTree, SplitOrientation};
use crate::legacy::{FocusDirection, LogicalWindowId, NodeId, Rect};
use slat_core::LayoutConfig;

#[test]
fn swapping_containers_moves_complete_disjoint_subtrees_by_slot() {
    let deep_a = ContainerNode::split(
        NodeId(1),
        SplitOrientation::Horizontal,
        vec![
            ContainerNode::leaf(NodeId(2), LogicalWindowId(1)),
            ContainerNode::leaf(NodeId(3), LogicalWindowId(2)),
        ],
        Some(vec![0.3, 0.7]),
    );
    let deep_b = ContainerNode::split(
        NodeId(4),
        SplitOrientation::Vertical,
        vec![
            ContainerNode::leaf(NodeId(5), LogicalWindowId(3)),
            ContainerNode::leaf(NodeId(6), LogicalWindowId(4)),
        ],
        Some(vec![0.6, 0.4]),
    );
    let root = ContainerNode::split(
        NodeId(7),
        SplitOrientation::Horizontal,
        vec![deep_a.clone(), deep_b.clone()],
        Some(vec![0.25, 0.75]),
    );
    let mut tree = ContainerTree::new(LayoutConfig::default());
    tree.set_root(Some(root));
    tree.set_focused_node(Some(NodeId(2)));

    assert!(tree.swap_containers(NodeId(1), NodeId(4)));
    let root = tree.root().unwrap();
    assert_eq!(root.ratios(), &[0.25, 0.75]);
    assert_eq!(root.children()[0].id(), NodeId(4));
    assert_eq!(root.children()[1].id(), NodeId(1));
    assert_eq!(root.children()[0].ratios(), &[0.6, 0.4]);
    assert_eq!(root.children()[1].ratios(), &[0.3, 0.7]);
    assert_eq!(tree.focused_node_id(), Some(NodeId(2)));
}

#[test]
fn swapping_ancestor_and_descendant_is_rejected_without_mutation() {
    let leaf = ContainerNode::leaf(NodeId(2), LogicalWindowId(1));
    let root = ContainerNode::split(
        NodeId(1),
        SplitOrientation::Horizontal,
        vec![leaf, ContainerNode::leaf(NodeId(3), LogicalWindowId(2))],
        Some(vec![0.5, 0.5]),
    );
    let mut tree = ContainerTree::new(LayoutConfig::default());
    tree.set_root(Some(root.clone()));
    assert!(!tree.swap_containers(NodeId(1), NodeId(2)));
    assert_eq!(tree.root(), Some(&root));
}

#[test]
fn directional_swap_uses_focused_container_not_descended_leaf() {
    let branch = ContainerNode::split(
        NodeId(1),
        SplitOrientation::Vertical,
        vec![
            ContainerNode::leaf(NodeId(2), LogicalWindowId(1)),
            ContainerNode::leaf(NodeId(3), LogicalWindowId(2)),
        ],
        Some(vec![0.5, 0.5]),
    );
    let root = ContainerNode::split(
        NodeId(4),
        SplitOrientation::Horizontal,
        vec![branch, ContainerNode::leaf(NodeId(5), LogicalWindowId(3))],
        Some(vec![0.5, 0.5]),
    );
    let mut tree = ContainerTree::new(LayoutConfig::default());
    tree.set_root(Some(root));
    tree.set_focused_node(Some(NodeId(1)));
    assert_eq!(
        tree.swap_direction(FocusDirection::Right),
        Some((NodeId(1), NodeId(5)))
    );
    assert_eq!(tree.root().unwrap().children()[1].id(), NodeId(1));
}

#[test]
fn detaching_a_container_uses_previous_sibling_and_preserves_other_ratio() {
    let branch = ContainerNode::split(
        NodeId(1),
        SplitOrientation::Horizontal,
        vec![
            ContainerNode::leaf(NodeId(2), LogicalWindowId(1)),
            ContainerNode::leaf(NodeId(3), LogicalWindowId(2)),
            ContainerNode::leaf(NodeId(4), LogicalWindowId(3)),
        ],
        Some(vec![0.2, 0.3, 0.5]),
    );
    let root = ContainerNode::split(
        NodeId(5),
        SplitOrientation::Vertical,
        vec![branch, ContainerNode::leaf(NodeId(6), LogicalWindowId(4))],
        Some(vec![0.6, 0.4]),
    );
    let mut tree = ContainerTree::new(LayoutConfig::default());
    tree.set_root(Some(root));
    tree.set_focused_node(Some(NodeId(3)));

    let detached = tree.detach_container(NodeId(3)).unwrap();
    assert_eq!(detached.all_leaves(), vec![(NodeId(3), LogicalWindowId(2))]);
    assert_eq!(tree.focused_node_id(), Some(NodeId(2)));
    assert_eq!(
        tree.root().unwrap().children()[0].ratios(),
        &[0.2 / 0.7, 0.5 / 0.7]
    );
}

#[test]
fn inserting_a_subtree_splits_the_destination_focus_slot_50_50() {
    let destination = ContainerNode::split(
        NodeId(1),
        SplitOrientation::Horizontal,
        vec![
            ContainerNode::leaf(NodeId(2), LogicalWindowId(1)),
            ContainerNode::leaf(NodeId(3), LogicalWindowId(2)),
        ],
        Some(vec![0.7, 0.3]),
    );
    let incoming = ContainerNode::split(
        NodeId(10),
        SplitOrientation::Vertical,
        vec![
            ContainerNode::leaf(NodeId(11), LogicalWindowId(10)),
            ContainerNode::leaf(NodeId(12), LogicalWindowId(11)),
        ],
        Some(vec![0.4, 0.6]),
    );
    let mut tree = ContainerTree::new(LayoutConfig::default());
    tree.set_root(Some(destination));
    tree.set_focused_node(Some(NodeId(3)));

    assert!(tree.insert_subtree(incoming.clone(), Rect::new(0.0, 0.0, 1000.0, 500.0)));
    let root = tree.root().unwrap();
    let inserted = &root.children()[1];
    assert!(inserted.is_split());
    assert_eq!(inserted.ratios(), &[0.5, 0.5]);
    assert!(inserted.find_node(NodeId(3)).is_some());
    assert_eq!(inserted.find_node(NodeId(10)), Some(&incoming));
    assert_eq!(tree.focused_node_id(), Some(NodeId(10)));
}

#[test]
fn swapping_windows_keeps_slot_ratios_and_window_focus() {
    let leaf_a = ContainerNode::leaf(NodeId(1), LogicalWindowId(1));
    let leaf_b = ContainerNode::leaf(NodeId(2), LogicalWindowId(2));
    let root = ContainerNode::split(
        NodeId(3),
        SplitOrientation::Horizontal,
        vec![leaf_a.clone(), leaf_b.clone()],
        Some(vec![0.7, 0.3]),
    );
    let mut tree = ContainerTree::new(LayoutConfig::default());
    tree.set_root(Some(root));
    tree.set_focused_node(Some(leaf_a.id()));

    assert!(tree.swap_windows(LogicalWindowId(1), LogicalWindowId(2)));

    assert_eq!(
        tree.all_window_ids(),
        vec![LogicalWindowId(2), LogicalWindowId(1)]
    );
    assert_eq!(tree.root().unwrap().ratios(), &[0.7, 0.3]);
    assert_eq!(tree.focused_node_id(), Some(leaf_a.id()));
    assert_eq!(tree.focused_window_id(), Some(LogicalWindowId(1)));
}
