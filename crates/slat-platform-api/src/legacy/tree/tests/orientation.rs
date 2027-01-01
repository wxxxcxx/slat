use super::super::{ContainerNode, ContainerTree, SplitOrientation};
use crate::legacy::{LogicalWindowId, NodeId};
use slat_core::LayoutConfig;

#[test]
fn orientation_flip_preserves_slot_ratios_children_and_focus_identity() {
    let mut tree = ContainerTree::new(LayoutConfig::default());
    let leaf_a = ContainerNode::leaf(NodeId(11), LogicalWindowId(1));
    let leaf_b = ContainerNode::leaf(NodeId(12), LogicalWindowId(2));
    let inner = ContainerNode::Split {
        id: NodeId(20),
        orientation: SplitOrientation::Horizontal,
        children: vec![
            leaf_b.clone(),
            ContainerNode::leaf(NodeId(13), LogicalWindowId(3)),
        ],
        ratios: vec![0.7, 0.3],
    };
    let root = ContainerNode::Split {
        id: NodeId(21),
        orientation: SplitOrientation::Horizontal,
        children: vec![leaf_a.clone(), inner.clone()],
        ratios: vec![0.4, 0.6],
    };
    tree.set_root(Some(root));
    tree.set_focused_node(Some(leaf_b.id()));

    assert!(tree.set_orientation(SplitOrientation::Vertical));

    let root = tree.root().unwrap();
    assert_eq!(root.orientation(), Some(SplitOrientation::Vertical));
    assert_eq!(root.ratios(), &[0.4, 0.6]);
    assert_eq!(root.children()[0].id(), leaf_a.id());
    let middle = &root.children()[1];
    assert_eq!(middle.orientation(), Some(SplitOrientation::Vertical));
    assert_eq!(middle.ratios(), &[0.7, 0.3]);
    assert_eq!(middle.children()[0].id(), leaf_b.id());
    assert_eq!(tree.focused_node_id(), Some(leaf_b.id()));
}

#[test]
fn matching_orientation_is_a_structural_noop() {
    let mut tree = ContainerTree::new(LayoutConfig::default());
    let leaf_a = ContainerNode::leaf(NodeId(1), LogicalWindowId(1));
    let leaf_b = ContainerNode::leaf(NodeId(2), LogicalWindowId(2));
    let root = ContainerNode::Split {
        id: NodeId(3),
        orientation: SplitOrientation::Horizontal,
        children: vec![leaf_a.clone(), leaf_b],
        ratios: vec![0.25, 0.75],
    };
    tree.set_root(Some(root.clone()));
    tree.set_focused_node(Some(leaf_a.id()));

    assert!(!tree.set_orientation(SplitOrientation::Horizontal));
    assert_eq!(tree.root(), Some(&root));
}

#[test]
fn focus_on_a_split_resolves_to_that_splits_parent() {
    let mut tree = ContainerTree::new(LayoutConfig::default());
    let leaf_a = ContainerNode::leaf(NodeId(1), LogicalWindowId(1));
    let leaf_b = ContainerNode::leaf(NodeId(2), LogicalWindowId(2));
    let leaf_c = ContainerNode::leaf(NodeId(3), LogicalWindowId(3));
    let middle_vertical = ContainerNode::Split {
        id: NodeId(4),
        orientation: SplitOrientation::Vertical,
        children: vec![leaf_b, leaf_c],
        ratios: vec![0.5, 0.5],
    };
    tree.set_root(Some(ContainerNode::Split {
        id: NodeId(5),
        orientation: SplitOrientation::Horizontal,
        children: vec![leaf_a, middle_vertical.clone()],
        ratios: vec![0.5, 0.5],
    }));
    tree.set_focused_node(Some(middle_vertical.id()));

    assert!(!tree.set_orientation(SplitOrientation::Horizontal));
    assert!(tree.set_orientation(SplitOrientation::Vertical));
    assert_eq!(
        tree.root().unwrap().orientation(),
        Some(SplitOrientation::Vertical)
    );
    assert_eq!(
        tree.root().unwrap().children()[1].orientation(),
        Some(SplitOrientation::Vertical)
    );
    assert_eq!(tree.focused_node_id(), Some(middle_vertical.id()));
}

#[test]
fn single_leaf_has_no_split_to_flip() {
    let mut tree = ContainerTree::new(LayoutConfig::default());
    let only = ContainerNode::leaf(NodeId(1), LogicalWindowId(1));
    tree.set_root(Some(only.clone()));
    tree.set_focused_node(Some(only.id()));

    assert!(!tree.set_orientation(SplitOrientation::Vertical));
    assert_eq!(tree.root(), Some(&only));
}

#[test]
fn orientation_words_are_case_insensitive_and_reject_prefixes() {
    assert_eq!(
        SplitOrientation::parse("HORIZONTAL"),
        Some(SplitOrientation::Horizontal)
    );
    assert_eq!(
        SplitOrientation::parse("Vertical"),
        Some(SplitOrientation::Vertical)
    );
    for invalid in ["diagonal", "", "horiz", "vert", "h", "v", "4300101"] {
        assert_eq!(SplitOrientation::parse(invalid), None);
    }
}
