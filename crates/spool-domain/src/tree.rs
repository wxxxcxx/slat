//! The Spool Container Tree and its dwindle/layout mutations.

use crate::{FocusDirection, FocusWrapping, LayoutConfig, NodeId, Rect, Size, WindowId};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitOrientation {
    Horizontal,
    Vertical,
}

impl SplitOrientation {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "horizontal" => Some(Self::Horizontal),
            "vertical" => Some(Self::Vertical),
            _ => None,
        }
    }

    pub const fn flipped(self) -> Self {
        match self {
            Self::Horizontal => Self::Vertical,
            Self::Vertical => Self::Horizontal,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ContainerNode {
    Leaf {
        id: NodeId,
        window_id: WindowId,
    },
    Split {
        id: NodeId,
        orientation: SplitOrientation,
        children: Vec<ContainerNode>,
        ratios: Vec<f64>,
    },
}

impl ContainerNode {
    pub fn leaf(id: NodeId, window_id: WindowId) -> Self {
        Self::Leaf { id, window_id }
    }

    pub fn split(
        id: NodeId,
        orientation: SplitOrientation,
        children: Vec<ContainerNode>,
        ratios: Option<Vec<f64>>,
    ) -> Self {
        let normalized = normalize_ratios(&children, ratios);
        Self::Split {
            id,
            orientation,
            children,
            ratios: normalized,
        }
    }

    pub const fn id(&self) -> NodeId {
        match self {
            Self::Leaf { id, .. } | Self::Split { id, .. } => *id,
        }
    }

    pub const fn is_leaf(&self) -> bool {
        matches!(self, Self::Leaf { .. })
    }

    pub const fn is_split(&self) -> bool {
        matches!(self, Self::Split { .. })
    }

    pub const fn window_id(&self) -> Option<WindowId> {
        match self {
            Self::Leaf { window_id, .. } => Some(*window_id),
            Self::Split { .. } => None,
        }
    }

    pub const fn orientation(&self) -> Option<SplitOrientation> {
        match self {
            Self::Leaf { .. } => None,
            Self::Split { orientation, .. } => Some(*orientation),
        }
    }

    pub fn children(&self) -> &[ContainerNode] {
        match self {
            Self::Leaf { .. } => &[],
            Self::Split { children, .. } => children,
        }
    }

    pub fn ratios(&self) -> &[f64] {
        match self {
            Self::Leaf { .. } => &[],
            Self::Split { ratios, .. } => ratios,
        }
    }

    pub fn all_leaves(&self) -> Vec<(NodeId, WindowId)> {
        match self {
            Self::Leaf { id, window_id } => vec![(*id, *window_id)],
            Self::Split { children, .. } => children
                .iter()
                .flat_map(ContainerNode::all_leaves)
                .collect(),
        }
    }

    pub fn find_node(&self, target: NodeId) -> Option<&ContainerNode> {
        if self.id() == target {
            return Some(self);
        }
        self.children()
            .iter()
            .find_map(|child| child.find_node(target))
    }

    pub fn find_leaf(&self, window_id: WindowId) -> Option<(NodeId, WindowId)> {
        self.all_leaves()
            .into_iter()
            .find(|(_, candidate)| *candidate == window_id)
    }

    fn replacing_node(&self, target: NodeId, new_node: &ContainerNode) -> ContainerNode {
        if self.id() == target {
            return new_node.clone();
        }
        match self {
            Self::Leaf { .. } => self.clone(),
            Self::Split {
                id,
                orientation,
                children,
                ratios,
            } => Self::Split {
                id: *id,
                orientation: *orientation,
                children: children
                    .iter()
                    .map(|child| child.replacing_node(target, new_node))
                    .collect(),
                ratios: ratios.clone(),
            },
        }
    }

    fn swapping_nodes(&self, first: NodeId, second: NodeId, node_a: &Self, node_b: &Self) -> Self {
        if self.id() == first {
            return node_b.clone();
        }
        if self.id() == second {
            return node_a.clone();
        }
        match self {
            Self::Leaf { .. } => self.clone(),
            Self::Split {
                id,
                orientation,
                children,
                ratios,
            } => Self::Split {
                id: *id,
                orientation: *orientation,
                children: children
                    .iter()
                    .map(|child| child.swapping_nodes(first, second, node_a, node_b))
                    .collect(),
                ratios: ratios.clone(),
            },
        }
    }

    /// Container rects tile `bounding_box` with no gaps. This is the geometry
    /// the layout tree owns; window usable rects are derived from it.
    pub fn compute_container_layout(&self, bounding_box: Rect) -> HashMap<NodeId, Rect> {
        let mut result = HashMap::new();
        self.compute_container_layout_into(bounding_box, &mut result);
        result
    }

    fn compute_container_layout_into(
        &self,
        bounding_box: Rect,
        result: &mut HashMap<NodeId, Rect>,
    ) {
        result.insert(self.id(), bounding_box);
        let Self::Split {
            orientation,
            children,
            ratios,
            ..
        } = self
        else {
            return;
        };
        if children.is_empty() {
            return;
        }
        if children.len() == 1 {
            children[0].compute_container_layout_into(bounding_box, result);
            return;
        }

        let count = children.len();
        let sum = ratios.iter().sum::<f64>();
        let normalized: Vec<f64> = if sum > 0.0 && ratios.len() == count {
            ratios.iter().map(|ratio| ratio / sum).collect()
        } else {
            vec![1.0 / count as f64; count]
        };
        let total = match orientation {
            SplitOrientation::Horizontal => bounding_box.size.width,
            SplitOrientation::Vertical => bounding_box.size.height,
        };
        let mut cursor = match orientation {
            SplitOrientation::Horizontal => bounding_box.origin.x,
            SplitOrientation::Vertical => bounding_box.origin.y,
        };
        for (child, ratio) in children.iter().zip(normalized) {
            let extent = total * ratio;
            let rect = match orientation {
                SplitOrientation::Horizontal => Rect::new(
                    cursor,
                    bounding_box.origin.y,
                    extent,
                    bounding_box.size.height,
                ),
                SplitOrientation::Vertical => Rect::new(
                    bounding_box.origin.x,
                    cursor,
                    bounding_box.size.width,
                    extent,
                ),
            };
            child.compute_container_layout_into(rect, result);
            cursor += extent;
        }
    }

    /// Leaf nodes get their usable (window) rect: the container rect inset by
    /// `container_padding` on every side. Split nodes keep their container rect
    /// so interaction code can find the boundary between adjacent containers.
    pub fn compute_layout(
        &self,
        bounding_box: Rect,
        container_padding: f64,
    ) -> HashMap<NodeId, Rect> {
        let mut result = HashMap::new();
        self.compute_layout_into(bounding_box, container_padding, &mut result);
        result
    }

    fn compute_layout_into(
        &self,
        bounding_box: Rect,
        container_padding: f64,
        result: &mut HashMap<NodeId, Rect>,
    ) {
        match self {
            Self::Leaf { .. } => {
                result.insert(self.id(), inset(bounding_box, container_padding));
            }
            Self::Split {
                orientation,
                children,
                ratios,
                ..
            } => {
                result.insert(self.id(), bounding_box);
                if children.len() == 1 {
                    children[0].compute_layout_into(bounding_box, container_padding, result);
                    return;
                }
                if children.is_empty() {
                    return;
                }
                let count = children.len();
                let sum = ratios.iter().sum::<f64>();
                let normalized: Vec<f64> = if sum > 0.0 && ratios.len() == count {
                    ratios.iter().map(|ratio| ratio / sum).collect()
                } else {
                    vec![1.0 / count as f64; count]
                };
                let total = match orientation {
                    SplitOrientation::Horizontal => bounding_box.size.width,
                    SplitOrientation::Vertical => bounding_box.size.height,
                };
                let mut cursor = match orientation {
                    SplitOrientation::Horizontal => bounding_box.origin.x,
                    SplitOrientation::Vertical => bounding_box.origin.y,
                };
                for (child, ratio) in children.iter().zip(normalized) {
                    let extent = total * ratio;
                    let rect = match orientation {
                        SplitOrientation::Horizontal => Rect::new(
                            cursor,
                            bounding_box.origin.y,
                            extent,
                            bounding_box.size.height,
                        ),
                        SplitOrientation::Vertical => Rect::new(
                            bounding_box.origin.x,
                            cursor,
                            bounding_box.size.width,
                            extent,
                        ),
                    };
                    child.compute_layout_into(rect, container_padding, result);
                    cursor += extent;
                }
            }
        }
    }
}

fn inset(rect: Rect, padding: f64) -> Rect {
    Rect::new(
        rect.origin.x + padding,
        rect.origin.y + padding,
        (rect.size.width - padding * 2.0).max(0.0),
        (rect.size.height - padding * 2.0).max(0.0),
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContainerTree {
    pub config: LayoutConfig,
    root: Option<ContainerNode>,
    focused_node_id: Option<NodeId>,
    focus_stack: HashMap<NodeId, Vec<NodeId>>,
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

    pub fn focused_window_id(&self) -> Option<WindowId> {
        self.focused_node_id
            .and_then(|id| self.root.as_ref()?.find_node(id))
            .and_then(ContainerNode::window_id)
    }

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

    /// i3's `get_tree_next`, reduced to the single-display tree Spool owns.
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

    pub fn all_leaves(&self) -> Vec<(NodeId, WindowId)> {
        self.root
            .as_ref()
            .map(ContainerNode::all_leaves)
            .unwrap_or_default()
    }

    pub fn all_window_ids(&self) -> Vec<WindowId> {
        self.all_leaves()
            .into_iter()
            .map(|(_, window_id)| window_id)
            .collect()
    }

    pub fn find_node(&self, id: NodeId) -> Option<&ContainerNode> {
        self.root.as_ref()?.find_node(id)
    }

    pub fn find_leaf(&self, window_id: WindowId) -> Option<(NodeId, WindowId)> {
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

    pub fn insert_dwindle(&mut self, window_ids: &[WindowId], screen_bounds: Rect) {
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

    pub fn insert(&mut self, window_id: WindowId, screen_bounds: Rect) {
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

    pub fn remove(&mut self, window_id: WindowId) {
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
    pub fn swap_windows(&mut self, first: WindowId, second: WindowId) -> bool {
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

    fn padded(&self, screen: Rect) -> Rect {
        Rect::new(
            screen.origin.x + self.config.space_padding.left,
            screen.origin.y + self.config.space_padding.top,
            (screen.size.width - self.config.space_padding.left - self.config.space_padding.right)
                .max(0.0),
            (screen.size.height - self.config.space_padding.top - self.config.space_padding.bottom)
                .max(0.0),
        )
    }

    fn take_id(&mut self) -> NodeId {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1_u64 << 32);
        NodeId(NEXT_ID.fetch_add(1, Ordering::Relaxed))
    }

    fn focus_fallback_after_removal(&self, target: NodeId) -> Vec<NodeId> {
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

    fn parent_of(&self, child_id: NodeId) -> Option<&ContainerNode> {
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

    fn record_focus(&mut self, node_id: NodeId) {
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

    fn cleanup_focus_stack(&mut self) {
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

    fn clear(&mut self) {
        self.root = None;
        self.focused_node_id = None;
        self.focus_stack.clear();
    }
}

fn normalize_ratios(children: &[ContainerNode], ratios: Option<Vec<f64>>) -> Vec<f64> {
    let count = children.len();
    if count == 0 {
        return Vec::new();
    }
    let Some(ratios) = ratios.filter(|ratios| ratios.len() == count) else {
        return vec![1.0 / count as f64; count];
    };
    let sum: f64 = ratios.iter().sum();
    if sum > 0.0 {
        ratios.into_iter().map(|ratio| ratio / sum).collect()
    } else {
        vec![1.0 / count as f64; count]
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

#[cfg(test)]
mod tests {
    use super::{ContainerNode, ContainerTree, NodeId, SplitOrientation};
    use crate::{FocusDirection, FocusWrapping, LayoutConfig, LayoutPadding, Rect, WindowId};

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

        tree.insert_dwindle(&[WindowId(101)], screen);

        let layouts = tree.compute_layout(screen);
        assert_eq!(layouts.len(), 1);
        let (_, rect) = layouts.into_iter().next().unwrap();
        assert_eq!(rect, Rect::new(10.0, 10.0, 980.0, 780.0));
        assert_eq!(tree.focused_window_id(), Some(WindowId(101)));
    }

    fn config(space_padding: f64, container_padding: f64) -> LayoutConfig {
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

    #[test]
    fn dwindle_follows_active_order_and_the_longer_edge() {
        let mut tree = ContainerTree::new(config(0.0, 10.0));
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);

        tree.insert_dwindle(&[WindowId(101), WindowId(102), WindowId(103)], screen);

        let layouts = tree.compute_layout(screen);
        let leaves = tree.all_leaves();
        let rect = |window_id| {
            let id = leaves
                .iter()
                .find(|(_, candidate)| *candidate == WindowId(window_id))
                .unwrap()
                .0;
            layouts[&id]
        };
        assert_eq!(rect(101), Rect::new(10.0, 10.0, 480.0, 780.0));
        assert_eq!(rect(102), Rect::new(510.0, 10.0, 480.0, 380.0));
        assert_eq!(rect(103), Rect::new(510.0, 410.0, 480.0, 380.0));
        assert_eq!(
            tree.all_window_ids(),
            vec![WindowId(101), WindowId(102), WindowId(103)]
        );
    }

    #[test]
    fn adjacent_windows_are_twice_the_container_padding_apart() {
        let mut tree = ContainerTree::new(config(10.0, 6.0));
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        tree.insert_dwindle(&[WindowId(101), WindowId(102)], screen);

        let layouts = tree.compute_layout(screen);
        let rect = |window_id| {
            let id = tree.find_leaf(WindowId(window_id)).unwrap().0;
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
        tree.insert_dwindle(&[WindowId(101), WindowId(102), WindowId(103)], screen);

        let layouts = tree.compute_layout(screen);
        let rect = |window_id| {
            let id = tree.find_leaf(WindowId(window_id)).unwrap().0;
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
            &[WindowId(101), WindowId(102)],
            Rect::new(0.0, 0.0, 1000.0, 800.0),
        );
        let layouts = touching.compute_layout(Rect::new(0.0, 0.0, 1000.0, 800.0));
        let rect = |window_id| {
            let id = touching.find_leaf(WindowId(window_id)).unwrap().0;
            layouts[&id]
        };
        assert_eq!(rect(101), Rect::new(0.0, 0.0, 500.0, 800.0));
        assert_eq!(rect(102), Rect::new(500.0, 0.0, 500.0, 800.0));

        let mut clamped = ContainerTree::new(config(0.0, 600.0));
        clamped.insert_dwindle(&[WindowId(101)], Rect::new(0.0, 0.0, 1000.0, 800.0));
        let layouts = clamped.compute_layout(Rect::new(0.0, 0.0, 1000.0, 800.0));
        let (_, rect) = layouts.into_iter().next().unwrap();
        assert_eq!(rect.size, crate::Size::new(0.0, 0.0));
    }

    #[test]
    fn container_layout_tiles_without_gaps() {
        let mut tree = ContainerTree::new(config(10.0, 6.0));
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        tree.insert_dwindle(&[WindowId(101), WindowId(102)], screen);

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
        tree.insert_dwindle(&[WindowId(101), WindowId(102)], screen);
        let focused = tree.find_leaf(WindowId(102)).unwrap().0;
        tree.set_focused_node(Some(focused));

        tree.insert(WindowId(103), screen);

        let layouts = tree.compute_layout(screen);
        let rect = |window_id| {
            let id = tree.find_leaf(WindowId(window_id)).unwrap().0;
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
            &[WindowId(101), WindowId(102)],
            Rect::new(0.0, 0.0, 1000.0, 800.0),
        );

        tree.remove(WindowId(102));

        assert_eq!(tree.all_window_ids(), vec![WindowId(101)]);
        assert!(tree.root().unwrap().is_leaf());
    }

    #[test]
    fn orientation_flip_preserves_slot_ratios_children_and_focus_identity() {
        let mut tree = ContainerTree::new(LayoutConfig::default());
        let leaf_a = ContainerNode::leaf(NodeId(11), WindowId(1));
        let leaf_b = ContainerNode::leaf(NodeId(12), WindowId(2));
        let inner = ContainerNode::Split {
            id: NodeId(20),
            orientation: SplitOrientation::Horizontal,
            children: vec![leaf_b.clone(), ContainerNode::leaf(NodeId(13), WindowId(3))],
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
        let leaf_a = ContainerNode::leaf(NodeId(1), WindowId(1));
        let leaf_b = ContainerNode::leaf(NodeId(2), WindowId(2));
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
        let leaf_a = ContainerNode::leaf(NodeId(1), WindowId(1));
        let leaf_b = ContainerNode::leaf(NodeId(2), WindowId(2));
        let leaf_c = ContainerNode::leaf(NodeId(3), WindowId(3));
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
        let only = ContainerNode::leaf(NodeId(1), WindowId(1));
        tree.set_root(Some(only.clone()));
        tree.set_focused_node(Some(only.id()));

        assert!(!tree.set_orientation(SplitOrientation::Vertical));
        assert_eq!(tree.root(), Some(&only));
    }

    fn focus_tree(wrapping: FocusWrapping) -> (ContainerTree, NodeId, NodeId, NodeId, NodeId) {
        let leaf_a = ContainerNode::leaf(NodeId(1), WindowId(1));
        let leaf_b = ContainerNode::leaf(NodeId(2), WindowId(2));
        let leaf_c = ContainerNode::leaf(NodeId(3), WindowId(3));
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
        assert_eq!(tree.focused_window_id(), Some(WindowId(1)));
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
        let leaf_x = ContainerNode::leaf(NodeId(10), WindowId(10));
        let leaf_a = ContainerNode::leaf(NodeId(11), WindowId(11));
        let leaf_b = ContainerNode::leaf(NodeId(12), WindowId(12));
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
        tree.remove(WindowId(1));
        assert_eq!(tree.focused_node_id(), Some(leaf_b));
        assert_eq!(tree.focused_window_id(), Some(WindowId(2)));

        tree.remove(WindowId(2));
        tree.remove(WindowId(3));
        assert_eq!(tree.focused_node_id(), None);
        assert_eq!(tree.focused_window_id(), None);
        assert_eq!(tree.root(), None);
        assert_ne!(leaf_a, leaf_b);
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

    #[test]
    fn swapping_containers_moves_complete_disjoint_subtrees_by_slot() {
        let deep_a = ContainerNode::split(
            NodeId(1),
            SplitOrientation::Horizontal,
            vec![
                ContainerNode::leaf(NodeId(2), WindowId(1)),
                ContainerNode::leaf(NodeId(3), WindowId(2)),
            ],
            Some(vec![0.3, 0.7]),
        );
        let deep_b = ContainerNode::split(
            NodeId(4),
            SplitOrientation::Vertical,
            vec![
                ContainerNode::leaf(NodeId(5), WindowId(3)),
                ContainerNode::leaf(NodeId(6), WindowId(4)),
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
        let leaf = ContainerNode::leaf(NodeId(2), WindowId(1));
        let root = ContainerNode::split(
            NodeId(1),
            SplitOrientation::Horizontal,
            vec![leaf, ContainerNode::leaf(NodeId(3), WindowId(2))],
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
                ContainerNode::leaf(NodeId(2), WindowId(1)),
                ContainerNode::leaf(NodeId(3), WindowId(2)),
            ],
            Some(vec![0.5, 0.5]),
        );
        let root = ContainerNode::split(
            NodeId(4),
            SplitOrientation::Horizontal,
            vec![branch, ContainerNode::leaf(NodeId(5), WindowId(3))],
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
                ContainerNode::leaf(NodeId(2), WindowId(1)),
                ContainerNode::leaf(NodeId(3), WindowId(2)),
                ContainerNode::leaf(NodeId(4), WindowId(3)),
            ],
            Some(vec![0.2, 0.3, 0.5]),
        );
        let root = ContainerNode::split(
            NodeId(5),
            SplitOrientation::Vertical,
            vec![branch, ContainerNode::leaf(NodeId(6), WindowId(4))],
            Some(vec![0.6, 0.4]),
        );
        let mut tree = ContainerTree::new(LayoutConfig::default());
        tree.set_root(Some(root));
        tree.set_focused_node(Some(NodeId(3)));

        let detached = tree.detach_container(NodeId(3)).unwrap();
        assert_eq!(detached.all_leaves(), vec![(NodeId(3), WindowId(2))]);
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
                ContainerNode::leaf(NodeId(2), WindowId(1)),
                ContainerNode::leaf(NodeId(3), WindowId(2)),
            ],
            Some(vec![0.7, 0.3]),
        );
        let incoming = ContainerNode::split(
            NodeId(10),
            SplitOrientation::Vertical,
            vec![
                ContainerNode::leaf(NodeId(11), WindowId(10)),
                ContainerNode::leaf(NodeId(12), WindowId(11)),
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
        let leaf_a = ContainerNode::leaf(NodeId(1), WindowId(1));
        let leaf_b = ContainerNode::leaf(NodeId(2), WindowId(2));
        let root = ContainerNode::split(
            NodeId(3),
            SplitOrientation::Horizontal,
            vec![leaf_a.clone(), leaf_b.clone()],
            Some(vec![0.7, 0.3]),
        );
        let mut tree = ContainerTree::new(LayoutConfig::default());
        tree.set_root(Some(root));
        tree.set_focused_node(Some(leaf_a.id()));

        assert!(tree.swap_windows(WindowId(1), WindowId(2)));

        assert_eq!(tree.all_window_ids(), vec![WindowId(2), WindowId(1)]);
        assert_eq!(tree.root().unwrap().ratios(), &[0.7, 0.3]);
        assert_eq!(tree.focused_node_id(), Some(leaf_a.id()));
        assert_eq!(tree.focused_window_id(), Some(WindowId(1)));
    }
}
