use super::node::{ContainerNode, SplitOrientation};
use super::state::ContainerTree;
use crate::legacy::{FocusDirection, NodeId};
use slat_core::FocusWrapping;
use std::collections::HashSet;

impl ContainerTree {
    /// i3's `con_descend_focused`: follow each split's MRU child until a leaf.
    pub fn descend_focused(&self, node: &ContainerNode) -> NodeId {
        let mut current = node;
        while let ContainerNode::Split { id, children, .. } = current {
            if children.is_empty() {
                return *id;
            }
            let mru = self.focus_stack.get(id).and_then(|order| {
                order
                    .iter()
                    .find_map(|candidate| children.iter().find(|child| child.id() == *candidate))
            });
            current = mru.unwrap_or(&children[0]);
        }
        current.id()
    }

    pub fn focus_parent(&mut self) -> Option<NodeId> {
        let current = self.focused_node_id?;
        let target = self
            .parent_of(current)
            .map(ContainerNode::id)
            .unwrap_or(current);
        self.set_focused_node(Some(target));
        Some(target)
    }

    pub fn focus_child(&mut self) -> Option<NodeId> {
        let current = self.focused_node_id?;
        let node = self.find_node(current)?;
        let target = self.descend_focused(node);
        self.set_focused_node(Some(target));
        Some(target)
    }

    /// i3's `get_tree_next`, reduced to the single-display tree Slat owns.
    pub fn get_tree_next(
        &self,
        start_node: &ContainerNode,
        direction: FocusDirection,
    ) -> Option<&ContainerNode> {
        let root = self.root.as_ref()?;
        if start_node.id() == root.id() {
            return None;
        }
        let target_orientation = direction.orientation();
        let mut current = start_node;
        let mut first_wrap = None;

        while current.id() != root.id() {
            let parent = self.parent_of(current.id())?;
            if parent.children().len() > 1 && parent.orientation() == Some(target_orientation) {
                let siblings = parent.children();
                let index = siblings
                    .iter()
                    .position(|child| child.id() == current.id())?;
                let next = if direction.is_before() {
                    index.checked_sub(1).map(|index| &siblings[index])
                } else {
                    siblings.get(index + 1)
                };
                if let Some(next) = next {
                    return Some(next);
                }
                let wrap = if direction.is_before() {
                    siblings.last()
                } else {
                    siblings.first()
                };
                match self.config.focus_wrapping {
                    FocusWrapping::Force => return wrap,
                    FocusWrapping::On | FocusWrapping::Workspace => {
                        if first_wrap.is_none() {
                            first_wrap = wrap;
                        }
                    }
                    FocusWrapping::Off => {}
                }
            }
            current = parent;
        }

        match self.config.focus_wrapping {
            FocusWrapping::On | FocusWrapping::Workspace => first_wrap,
            FocusWrapping::Off | FocusWrapping::Force => None,
        }
    }

    pub fn focus_direction(&mut self, direction: FocusDirection) -> Option<NodeId> {
        let current_id = self.focused_node_id?;
        let current = self.find_node(current_id)?;
        let Some(target) = self.get_tree_next(current, direction) else {
            return Some(current_id);
        };
        let leaf = self.descend_focused(target);
        self.set_focused_node(Some(leaf));
        Some(leaf)
    }

    pub fn focus_next(&mut self) -> Option<NodeId> {
        let current = self.focused_node_id?;
        let parent = self.parent_of(current)?;
        let direction = match parent.orientation()? {
            SplitOrientation::Horizontal => FocusDirection::Right,
            SplitOrientation::Vertical => FocusDirection::Down,
        };
        self.focus_direction(direction)
    }

    pub fn focus_prev(&mut self) -> Option<NodeId> {
        let current = self.focused_node_id?;
        let parent = self.parent_of(current)?;
        let direction = match parent.orientation()? {
            SplitOrientation::Horizontal => FocusDirection::Left,
            SplitOrientation::Vertical => FocusDirection::Up,
        };
        self.focus_direction(direction)
    }

    pub(super) fn focus_fallback_after_removal(&self, target: NodeId) -> Vec<NodeId> {
        let Some(parent) = self.parent_of(target) else {
            return Vec::new();
        };
        let mut fallback = Vec::new();
        if let Some(index) = parent
            .children()
            .iter()
            .position(|child| child.id() == target)
            && let Some(previous) = index.checked_sub(1)
        {
            fallback.push(parent.children()[previous].id());
        }
        fallback.push(parent.id());
        fallback
    }

    pub(super) fn record_focus(&mut self, node_id: NodeId) {
        if self
            .root
            .as_ref()
            .and_then(|root| root.find_node(node_id))
            .is_none()
        {
            return;
        }
        let mut current = node_id;
        while let Some(parent) = self.parent_of(current) {
            let parent_id = parent.id();
            let children = parent.children().to_vec();
            let mut order = self.focus_stack.remove(&parent_id).unwrap_or_default();
            order.retain(|id| *id != current);
            order.insert(0, current);
            for child in &children {
                if !order.contains(&child.id()) {
                    order.push(child.id());
                }
            }
            let child_ids: HashSet<_> = children.iter().map(ContainerNode::id).collect();
            order.retain(|id| child_ids.contains(id));
            self.focus_stack.insert(parent_id, order);
            current = parent_id;
        }
    }

    pub(super) fn cleanup_focus_stack(&mut self) {
        let Some(root) = self.root.as_ref() else {
            self.focus_stack.clear();
            return;
        };
        fn collect(node: &ContainerNode, ids: &mut HashSet<NodeId>) {
            ids.insert(node.id());
            for child in node.children() {
                collect(child, ids);
            }
        }
        let mut live = HashSet::new();
        collect(root, &mut live);
        self.focus_stack.retain(|id, _| live.contains(id));
        for order in self.focus_stack.values_mut() {
            order.retain(|id| live.contains(id));
        }
    }
}
