use super::node::ContainerNode;
use crate::{LayoutConfig, LogicalWindowId, NodeId, Rect};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, PartialEq)]
pub struct ContainerTree {
    pub config: LayoutConfig,
    pub(super) root: Option<ContainerNode>,
    pub(super) focused_node_id: Option<NodeId>,
    pub(super) focus_stack: HashMap<NodeId, Vec<NodeId>>,
}

impl ContainerTree {
    pub fn new(config: LayoutConfig) -> Self {
        Self {
            config,
            root: None,
            focused_node_id: None,
            focus_stack: HashMap::new(),
        }
    }

    pub fn root(&self) -> Option<&ContainerNode> {
        self.root.as_ref()
    }

    pub fn focused_node_id(&self) -> Option<NodeId> {
        self.focused_node_id
    }

    pub fn focused_window_id(&self) -> Option<LogicalWindowId> {
        self.focused_node_id
            .and_then(|id| self.root.as_ref()?.find_node(id))
            .and_then(ContainerNode::window_id)
    }

    pub fn all_leaves(&self) -> Vec<(NodeId, LogicalWindowId)> {
        self.root
            .as_ref()
            .map(ContainerNode::all_leaves)
            .unwrap_or_default()
    }

    pub fn all_window_ids(&self) -> Vec<LogicalWindowId> {
        self.all_leaves()
            .into_iter()
            .map(|(_, window_id)| window_id)
            .collect()
    }

    pub fn find_node(&self, id: NodeId) -> Option<&ContainerNode> {
        self.root.as_ref()?.find_node(id)
    }

    pub fn find_leaf(&self, window_id: LogicalWindowId) -> Option<(NodeId, LogicalWindowId)> {
        self.root.as_ref()?.find_leaf(window_id)
    }

    pub fn set_root(&mut self, root: Option<ContainerNode>) {
        self.root = root;
        self.cleanup_focus_stack();
        if self.focused_node_id.is_none()
            || self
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
        if let Some(id) = self.focused_node_id {
            self.record_focus(id);
        }
    }

    pub fn set_focused_node(&mut self, id: Option<NodeId>) {
        self.focused_node_id = id;
        if let Some(id) = id {
            self.record_focus(id);
        }
    }

    pub fn compute_layout(&self, screen_bounds: Rect) -> HashMap<NodeId, Rect> {
        let Some(root) = self.root.as_ref() else {
            return HashMap::new();
        };
        root.compute_layout(self.padded(screen_bounds), self.config.container_padding)
    }

    /// Container rects only, including split nodes. Focus backdrops and split
    /// handles use these; everything that touches a real window uses
    /// `compute_layout`.
    pub fn compute_container_layout(&self, screen_bounds: Rect) -> HashMap<NodeId, Rect> {
        let Some(root) = self.root.as_ref() else {
            return HashMap::new();
        };
        root.compute_container_layout(self.padded(screen_bounds))
    }

    pub(super) fn padded(&self, screen: Rect) -> Rect {
        Rect::new(
            screen.origin.x + self.config.space_padding.left,
            screen.origin.y + self.config.space_padding.top,
            (screen.size.width - self.config.space_padding.left - self.config.space_padding.right)
                .max(0.0),
            (screen.size.height - self.config.space_padding.top - self.config.space_padding.bottom)
                .max(0.0),
        )
    }

    pub(super) fn take_id(&mut self) -> NodeId {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1_u64 << 32);
        NodeId(NEXT_ID.fetch_add(1, Ordering::Relaxed))
    }

    pub(super) fn parent_of(&self, child_id: NodeId) -> Option<&ContainerNode> {
        fn visit(node: &ContainerNode, target: NodeId) -> Option<&ContainerNode> {
            for child in node.children() {
                if child.id() == target {
                    return Some(node);
                }
                if let Some(parent) = visit(child, target) {
                    return Some(parent);
                }
            }
            None
        }
        self.root.as_ref().and_then(|root| visit(root, child_id))
    }

    pub(super) fn clear(&mut self) {
        self.root = None;
        self.focused_node_id = None;
        self.focus_stack.clear();
    }
}
