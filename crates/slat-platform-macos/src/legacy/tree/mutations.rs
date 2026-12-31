use super::node::{ContainerNode, SplitOrientation};
use super::state::ContainerTree;
use crate::legacy::{FocusDirection, LogicalWindowId, NodeId, Rect, Size};
use std::collections::HashSet;

impl ContainerTree {
    pub fn insert_dwindle(&mut self, window_ids: &[LogicalWindowId], screen_bounds: Rect) {
        let Some((&first_window, rest)) = window_ids.split_first() else {
            self.clear();
            return;
        };
        let padded = self.padded(screen_bounds);
        let first_id = self.take_id();
        let first = ContainerNode::leaf(first_id, first_window);
        self.root = Some(first.clone());
        self.focused_node_id = Some(first_id);
        let mut last_placed = first_id;
        // Invariant: `root` is `Some` for the whole loop (set before it, only
        // ever replaced by a fresh `Some(split)` inside), and `last_placed` was
        // created in this loop so `find_node` always locates it.
        #[allow(clippy::unwrap_used)]
        for window_id in rest {
            let layouts = self
                .root
                .as_ref()
                .map(|root| root.compute_layout(padded, self.config.container_padding))
                .unwrap_or_default();
            let target_rect = layouts[&last_placed];
            let target = self
                .root
                .as_ref()
                .unwrap()
                .find_node(last_placed)
                .unwrap()
                .clone();
            let orientation = if target_rect.size.width >= target_rect.size.height {
                SplitOrientation::Horizontal
            } else {
                SplitOrientation::Vertical
            };
            let new_id = self.take_id();
            let split_id = self.take_id();
            let new_leaf = ContainerNode::leaf(new_id, *window_id);
            let split = ContainerNode::split(
                split_id,
                orientation,
                vec![target, new_leaf],
                Some(vec![0.5, 0.5]),
            );
            self.root = Some(
                self.root
                    .as_ref()
                    .unwrap()
                    .replacing_node(last_placed, &split),
            );
            last_placed = new_id;
        }
        self.focused_node_id = Some(first_id);
        self.cleanup_focus_stack();
        self.record_focus(first_id);
    }

    pub fn insert(&mut self, window_id: LogicalWindowId, screen_bounds: Rect) {
        let new_id = self.take_id();
        let new_leaf = ContainerNode::leaf(new_id, window_id);
        let Some(root) = self.root.clone() else {
            self.root = Some(new_leaf);
            self.focused_node_id = Some(new_id);
            return;
        };
        let target_id = self
            .focused_node_id
            .filter(|id| root.find_node(*id).is_some())
            .unwrap_or_else(|| root.all_leaves()[0].0);
        let layouts = self.compute_layout(screen_bounds);
        let target_rect = layouts[&target_id];
        let orientation = if target_rect.size.width >= target_rect.size.height {
            SplitOrientation::Horizontal
        } else {
            SplitOrientation::Vertical
        };
        // Invariant: `target_id` is either the focus id verified present via
        // `root.find_node(..).is_some()` above, or the first existing leaf.
        #[allow(clippy::unwrap_used)]
        let target = root.find_node(target_id).unwrap().clone();
        let split_id = self.take_id();
        let split = ContainerNode::split(
            split_id,
            orientation,
            vec![target, new_leaf],
            Some(vec![0.5, 0.5]),
        );
        self.root = Some(root.replacing_node(target_id, &split));
        self.focused_node_id = Some(new_id);
        self.cleanup_focus_stack();
        self.record_focus(new_id);
    }

    pub fn remove(&mut self, window_id: LogicalWindowId) {
        let Some((target_id, _)) = self.find_leaf(window_id) else {
            return;
        };
        let Some(root) = self.root.take() else {
            return;
        };
        if root.id() == target_id {
            self.focused_node_id = None;
            self.cleanup_focus_stack();
            return;
        }
        self.root = prune(root, target_id);
        self.cleanup_focus_stack();
        if self
            .focused_node_id
            .is_some_and(|id| self.find_node(id).is_none())
        {
            self.focused_node_id = self.root.as_ref().map(|root| {
                root.all_leaves()
                    .first()
                    .map(|(id, _)| *id)
                    .unwrap_or(root.id())
            });
        }
    }

    /// Removes and returns an entire tiling container subtree. Focus follows
    /// the confirmed fallback order: previous sibling, parent, first remaining
    /// container, then none.
    pub fn detach_container(&mut self, node_id: NodeId) -> Option<ContainerNode> {
        let root = self.root.as_ref()?.clone();
        let target = root.find_node(node_id)?.clone();
        let fallback = self.focus_fallback_after_removal(node_id);
        if root.id() == node_id {
            self.root = None;
            self.focused_node_id = None;
            self.focus_stack.clear();
            return Some(target);
        }
        self.root = prune(root, node_id);
        self.cleanup_focus_stack();
        self.focused_node_id = fallback
            .into_iter()
            .chain(
                self.root
                    .as_ref()
                    .and_then(|root| root.all_leaves().first().map(|(id, _)| *id)),
            )
            .find(|candidate| self.find_node(*candidate).is_some());
        if let Some(focused) = self.focused_node_id {
            self.record_focus(focused);
        }
        Some(target)
    }

    /// Inserts a detached subtree at the focused slot without retiling the
    /// destination. The destination and incoming subtrees become 50/50
    /// siblings; an empty destination accepts the subtree as its root.
    pub fn insert_subtree(&mut self, subtree: ContainerNode, screen_bounds: Rect) -> bool {
        let incoming_id = subtree.id();
        let Some(root) = self.root.clone() else {
            self.root = Some(subtree);
            self.focused_node_id = Some(incoming_id);
            self.cleanup_focus_stack();
            self.record_focus(incoming_id);
            return true;
        };
        if root.find_node(incoming_id).is_some() {
            return false;
        }
        let target_id = self
            .focused_node_id
            .filter(|id| root.find_node(*id).is_some())
            .unwrap_or(root.id());
        let layouts = self.compute_layout(screen_bounds);
        let Some(target_rect) = layouts.get(&target_id).copied() else {
            return false;
        };
        let orientation = if target_rect.size.width >= target_rect.size.height {
            SplitOrientation::Horizontal
        } else {
            SplitOrientation::Vertical
        };
        let Some(target) = root.find_node(target_id).cloned() else {
            return false;
        };
        let split_id = self.take_id();
        let split = ContainerNode::split(
            split_id,
            orientation,
            vec![target, subtree],
            Some(vec![0.5, 0.5]),
        );
        self.root = Some(root.replacing_node(target_id, &split));
        self.focused_node_id = Some(incoming_id);
        self.cleanup_focus_stack();
        self.record_focus(incoming_id);
        true
    }

    /// Swaps two leaf slots while preserving split shape, ratios, and the focused
    /// node identity. Focus therefore follows the window into its new slot.
    pub fn swap_windows(&mut self, first: LogicalWindowId, second: LogicalWindowId) -> bool {
        if first == second {
            return false;
        }
        let Some(root) = self.root.clone() else {
            return false;
        };
        let Some((first_id, _)) = root.find_leaf(first) else {
            return false;
        };
        let Some((second_id, _)) = root.find_leaf(second) else {
            return false;
        };
        let Some(node_a) = root.find_node(first_id).cloned() else {
            return false;
        };
        let Some(node_b) = root.find_node(second_id).cloned() else {
            return false;
        };
        self.root = Some(root.swapping_nodes(first_id, second_id, &node_a, &node_b));
        self.cleanup_focus_stack();
        true
    }

    /// Swaps two disjoint tiling-container subtrees. Parent split structure,
    /// slot ratios, ContainerIDs, and both internal subtree shapes stay intact.
    pub fn swap_containers(&mut self, first: NodeId, second: NodeId) -> bool {
        if first == second {
            return false;
        }
        let Some(root) = self.root.clone() else {
            return false;
        };
        let Some(node_a) = root.find_node(first).cloned() else {
            return false;
        };
        let Some(node_b) = root.find_node(second).cloned() else {
            return false;
        };
        if node_a.find_node(second).is_some() || node_b.find_node(first).is_some() {
            return false;
        }
        self.root = Some(root.swapping_nodes(first, second, &node_a, &node_b));
        self.cleanup_focus_stack();
        true
    }

    /// Swaps the focused container with the nearest container reached by the
    /// same i3 tree walk used for directional focus. Unlike drag-to-swap, this
    /// does not descend a focused split to one of its leaves.
    pub fn swap_direction(&mut self, direction: FocusDirection) -> Option<(NodeId, NodeId)> {
        let focused_id = self.focused_node_id?;
        let focused = self.find_node(focused_id)?;
        let target_id = self.get_tree_next(focused, direction)?.id();
        self.swap_containers(focused_id, target_id)
            .then_some((focused_id, target_id))
    }

    pub fn set_orientation(&mut self, orientation: SplitOrientation) -> bool {
        let Some(focused) = self.focused_node_id else {
            return false;
        };
        let Some(target) = self.parent_of(focused) else {
            return false;
        };
        if target.orientation() == Some(orientation) {
            return false;
        }
        let mut chain = HashSet::new();
        let mut cursor = Some(target);
        while let Some(node) = cursor {
            if node.is_split() {
                chain.insert(node.id());
                cursor = self.parent_of(node.id());
            } else {
                break;
            }
        }
        if chain.is_empty() {
            return false;
        }
        // Invariant: a `focused_node_id` implies a node was inserted, so the
        // root exists; a missing parent already returned false above.
        #[allow(clippy::unwrap_used)]
        let root = self.root.as_ref().unwrap();
        self.root = Some(flip_chain(root, &chain));
        self.cleanup_focus_stack();
        true
    }

    pub fn adjust_ratio(
        &mut self,
        split_id: NodeId,
        left_index: usize,
        delta: f64,
        min_size: Size,
        parent_rect: Rect,
    ) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let Some(ContainerNode::Split {
            orientation,
            children,
            ratios,
            ..
        }) = root.find_node(split_id)
        else {
            return;
        };
        let right_index = left_index + 1;
        if right_index >= children.len() {
            return;
        }
        let total_dimension = match orientation {
            SplitOrientation::Horizontal => parent_rect.size.width,
            SplitOrientation::Vertical => parent_rect.size.height,
        };
        let minimum = if total_dimension > 0.0 {
            (if *orientation == SplitOrientation::Horizontal {
                min_size.width
            } else {
                min_size.height
            }) / total_dimension
        } else {
            0.05
        };
        let mut next_ratios = ratios.clone();
        let combined = next_ratios[left_index] + next_ratios[right_index];
        let proposed_left = (next_ratios[left_index] + delta)
            .max(minimum)
            .min(combined - minimum);
        next_ratios[left_index] = proposed_left;
        next_ratios[right_index] = combined - proposed_left;
        let replacement = ContainerNode::Split {
            id: split_id,
            orientation: *orientation,
            children: children.clone(),
            ratios: next_ratios,
        };
        self.root = Some(root.replacing_node(split_id, &replacement));
    }
}

fn prune(node: ContainerNode, target: NodeId) -> Option<ContainerNode> {
    match node {
        ContainerNode::Leaf { id, .. } if id == target => None,
        ContainerNode::Leaf { .. } => Some(node),
        ContainerNode::Split {
            id,
            orientation,
            children,
            ratios,
        } => {
            let mut remaining_children = Vec::new();
            let mut remaining_ratios = Vec::new();
            for (index, child) in children.into_iter().enumerate() {
                if child.id() == target {
                    continue;
                }
                if let Some(child) = prune(child, target) {
                    remaining_children.push(child);
                    remaining_ratios.push(ratios.get(index).copied().unwrap_or(1.0));
                }
            }
            match remaining_children.len() {
                0 => None,
                1 => remaining_children.into_iter().next(),
                _ => Some(ContainerNode::split(
                    id,
                    orientation,
                    remaining_children,
                    Some(remaining_ratios),
                )),
            }
        }
    }
}

fn flip_chain(node: &ContainerNode, chain: &HashSet<NodeId>) -> ContainerNode {
    match node {
        ContainerNode::Leaf { .. } => node.clone(),
        ContainerNode::Split {
            id,
            orientation,
            children,
            ratios,
        } => ContainerNode::Split {
            id: *id,
            orientation: if chain.contains(id) {
                orientation.flipped()
            } else {
                *orientation
            },
            children: children
                .iter()
                .map(|child| flip_chain(child, chain))
                .collect(),
            ratios: ratios.clone(),
        },
    }
}
