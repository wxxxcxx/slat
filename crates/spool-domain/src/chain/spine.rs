use super::profile::SlotProfile;
use super::window_chain::WindowChain;
use crate::{ContainerNode, ContainerTree, LayoutConfig, NodeId, SplitOrientation};

const SPINE_SPLIT_ID_BASE: u64 = 1_u64 << 48;

/// Builds the disposable n-level binary Spine Tree for one layout pass.
pub fn spine_tree(
    chain: &WindowChain,
    profile: &SlotProfile,
    config: LayoutConfig,
) -> ContainerTree {
    let mut tree = ContainerTree::new(config);
    if chain.is_empty() {
        return tree;
    }

    let windows = chain.window_ids();
    let mut root =
        ContainerNode::leaf(spine_leaf_id(windows.len() - 1), windows[windows.len() - 1]);
    for slot in (0..windows.len() - 1).rev() {
        let orientation = spine_split_orientation(slot);
        root = ContainerNode::Split {
            id: spine_split_id(slot),
            orientation,
            children: vec![
                ContainerNode::leaf(spine_leaf_id(slot), windows[slot]),
                root,
            ],
            ratios: profile.tree_weights(slot).to_vec(),
        };
    }
    tree.set_root(Some(root));
    tree
}

/// The spine split for `slot` alternates orientation with depth; every reader
/// of that parity goes through here so the scheme lives in exactly one place.
pub fn spine_split_orientation(slot: usize) -> SplitOrientation {
    if slot.is_multiple_of(2) {
        SplitOrientation::Horizontal
    } else {
        SplitOrientation::Vertical
    }
}

pub fn spine_leaf_id(slot: usize) -> NodeId {
    NodeId((slot as u64) + 1)
}

pub fn spine_split_id(depth: usize) -> NodeId {
    NodeId(SPINE_SPLIT_ID_BASE + depth as u64)
}

pub fn spine_slot_for_split_id(split_id: NodeId) -> Option<usize> {
    split_id
        .0
        .checked_sub(SPINE_SPLIT_ID_BASE)
        .map(|slot| slot as usize)
}
