use crate::{LogicalWindowId, NodeId, Rect};
use std::collections::HashMap;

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
        window_id: LogicalWindowId,
    },
    Split {
        id: NodeId,
        orientation: SplitOrientation,
        children: Vec<ContainerNode>,
        ratios: Vec<f64>,
    },
}

impl ContainerNode {
    pub fn leaf(id: NodeId, window_id: LogicalWindowId) -> Self {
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

    pub const fn window_id(&self) -> Option<LogicalWindowId> {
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

    pub fn all_leaves(&self) -> Vec<(NodeId, LogicalWindowId)> {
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

    pub fn find_leaf(&self, window_id: LogicalWindowId) -> Option<(NodeId, LogicalWindowId)> {
        self.all_leaves()
            .into_iter()
            .find(|(_, candidate)| *candidate == window_id)
    }

    pub(super) fn replacing_node(&self, target: NodeId, new_node: &ContainerNode) -> ContainerNode {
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

    pub(super) fn swapping_nodes(
        &self,
        first: NodeId,
        second: NodeId,
        node_a: &Self,
        node_b: &Self,
    ) -> Self {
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
