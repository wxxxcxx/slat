use super::super::{ContainerNode, ContainerTree, SplitOrientation};
use crate::legacy::{LogicalWindowId, NodeId};
use slat_core::{FocusWrapping, LayoutConfig, LayoutPadding};

pub(super) fn config(space_padding: f64, container_padding: f64) -> LayoutConfig {
    LayoutConfig {
        space_padding: LayoutPadding {
            top: space_padding,
            bottom: space_padding,
            left: space_padding,
            right: space_padding,
        },
        container_padding,
        ..LayoutConfig::default()
    }
}

pub(super) fn focus_tree(
    wrapping: FocusWrapping,
) -> (ContainerTree, NodeId, NodeId, NodeId, NodeId) {
    let leaf_a = ContainerNode::leaf(NodeId(1), LogicalWindowId(1));
    let leaf_b = ContainerNode::leaf(NodeId(2), LogicalWindowId(2));
    let leaf_c = ContainerNode::leaf(NodeId(3), LogicalWindowId(3));
    let vertical = ContainerNode::split(
        NodeId(4),
        SplitOrientation::Vertical,
        vec![leaf_b, leaf_c],
        None,
    );
    let root = ContainerNode::split(
        NodeId(5),
        SplitOrientation::Horizontal,
        vec![leaf_a.clone(), vertical.clone()],
        None,
    );
    let mut tree = ContainerTree::new(LayoutConfig {
        focus_wrapping: wrapping,
        ..LayoutConfig::default()
    });
    tree.set_root(Some(root));
    tree.set_focused_node(Some(leaf_a.id()));
    (tree, leaf_a.id(), vertical.id(), NodeId(2), NodeId(3))
}
