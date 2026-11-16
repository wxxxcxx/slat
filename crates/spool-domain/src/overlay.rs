//! Split-handle geometry and pointer interaction.

use crate::{ContainerNode, ContainerTree, NodeId, Point, Rect, SplitOrientation};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerCursor {
    Arrow,
    HorizontalResize,
    VerticalResize,
}

pub trait InteractionPresenting {
    fn present_drag_target(&mut self, target: Option<Rect>);
    fn update_split_handles(&mut self, placements: &[SplitHandlePlacement]);
    fn set_cursor(&mut self, cursor: PointerCursor);
}

impl PointerCursor {
    pub const fn for_handle(handle: &SplitHandlePlacement) -> Self {
        match handle.orientation {
            SplitOrientation::Horizontal => Self::HorizontalResize,
            SplitOrientation::Vertical => Self::VerticalResize,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SplitHandlePlacement {
    pub split_id: NodeId,
    pub left_child_index: usize,
    pub orientation: SplitOrientation,
    pub gap_rect: Rect,
    pub parent_rect: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplitHandleDelta {
    pub split_id: NodeId,
    pub left_child_index: usize,
    pub delta: f64,
    pub parent_rect: Rect,
}

pub fn split_handle_placements(
    tree: &ContainerTree,
    screen_bounds: Rect,
) -> Vec<SplitHandlePlacement> {
    let Some(root) = tree.root() else {
        return Vec::new();
    };
    let layouts = tree.compute_layout(screen_bounds);
    let mut placements = Vec::new();
    collect(root, &layouts, tree.config.gap, &mut placements);
    placements
}

fn collect(
    node: &ContainerNode,
    layouts: &std::collections::HashMap<NodeId, Rect>,
    gap: f64,
    placements: &mut Vec<SplitHandlePlacement>,
) {
    let ContainerNode::Split {
        id,
        orientation,
        children,
        ..
    } = node
    else {
        return;
    };
    if children.len() > 1
        && let Some(parent_rect) = layouts.get(id).copied()
    {
        for (left_child_index, pair) in children.windows(2).enumerate() {
            let Some(left) = layouts.get(&pair[0].id()).copied() else {
                continue;
            };
            if !layouts.contains_key(&pair[1].id()) {
                continue;
            }
            let gap_rect = match orientation {
                SplitOrientation::Horizontal => Rect::new(
                    left.origin.x + left.size.width,
                    left.origin.y,
                    gap,
                    left.size.height,
                ),
                SplitOrientation::Vertical => Rect::new(
                    left.origin.x,
                    left.origin.y + left.size.height,
                    left.size.width,
                    gap,
                ),
            };
            placements.push(SplitHandlePlacement {
                split_id: *id,
                left_child_index,
                orientation: *orientation,
                gap_rect,
                parent_rect,
            });
        }
    }
    for child in children {
        collect(child, layouts, gap, placements);
    }
}

pub fn split_handle_at(
    point: Point,
    placements: &[SplitHandlePlacement],
) -> Option<&SplitHandlePlacement> {
    placements
        .iter()
        .find(|placement| placement.gap_rect.contains(point))
}

#[derive(Debug, Default)]
pub struct SplitHandleDrag {
    active: Option<SplitHandlePlacement>,
    last_point: Option<Point>,
}

impl SplitHandleDrag {
    pub fn begin(&mut self, point: Point, placements: &[SplitHandlePlacement]) -> bool {
        let Some(placement) = split_handle_at(point, placements).cloned() else {
            self.end();
            return false;
        };
        self.active = Some(placement);
        self.last_point = Some(point);
        true
    }

    pub fn drag(&mut self, point: Point) -> Option<SplitHandleDelta> {
        let placement = self.active.as_ref()?;
        let previous = self.last_point.replace(point)?;
        let delta = match placement.orientation {
            SplitOrientation::Horizontal => (point.x - previous.x) / 1000.0,
            // AppKit y grows upward; engine coordinates grow downward.
            SplitOrientation::Vertical => -(point.y - previous.y) / 800.0,
        };
        if delta.abs() <= 0.001 {
            return None;
        }
        Some(SplitHandleDelta {
            split_id: placement.split_id,
            left_child_index: placement.left_child_index,
            delta,
            parent_rect: placement.parent_rect,
        })
    }

    pub fn end(&mut self) -> bool {
        self.last_point = None;
        self.active.take().is_some()
    }

    pub const fn is_active(&self) -> bool {
        self.active.is_some()
    }

    pub fn cursor(&self) -> Option<PointerCursor> {
        self.active.as_ref().map(PointerCursor::for_handle)
    }
}

#[cfg(test)]
mod tests {
    use super::{PointerCursor, SplitHandleDrag, split_handle_at, split_handle_placements};
    use crate::{
        ContainerNode, ContainerTree, LayoutConfig, LayoutPadding, NodeId, Point, Rect,
        SplitOrientation,
    };

    fn split_tree() -> ContainerTree {
        let root = ContainerNode::split(
            NodeId(3),
            SplitOrientation::Horizontal,
            vec![
                ContainerNode::leaf(NodeId(1), crate::WindowId(101)),
                ContainerNode::leaf(NodeId(2), crate::WindowId(102)),
            ],
            Some(vec![0.5, 0.5]),
        );
        let mut tree = ContainerTree::new(LayoutConfig {
            padding: LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            },
            gap: 10.0,
            min_container_size: crate::Size::new(100.0, 100.0),
            ..LayoutConfig::default()
        });
        tree.set_root(Some(root));
        tree
    }

    #[test]
    fn handles_are_placed_in_each_sibling_gap() {
        let tree = split_tree();
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let handles = split_handle_placements(&tree, screen);
        assert_eq!(handles.len(), 1);
        assert_eq!(handles[0].split_id, NodeId(3));
        assert_eq!(handles[0].left_child_index, 0);
        assert_eq!(handles[0].gap_rect, Rect::new(495.0, 0.0, 10.0, 800.0));
        assert_eq!(
            split_handle_at(Point::new(500.0, 400.0), &handles).map(|handle| handle.split_id),
            Some(NodeId(3))
        );
    }

    #[test]
    fn cursor_and_drag_delta_follow_handle_orientation() {
        let tree = split_tree();
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let handles = split_handle_placements(&tree, screen);
        let mut drag = SplitHandleDrag::default();
        assert_eq!(
            split_handle_at(Point::new(500.0, 400.0), &handles).map(PointerCursor::for_handle),
            Some(PointerCursor::HorizontalResize)
        );
        assert!(drag.begin(Point::new(500.0, 400.0), &handles));
        let change = drag
            .drag(Point::new(600.0, 400.0))
            .expect("a horizontal drag produces one ratio delta");
        assert_eq!(change.split_id, NodeId(3));
        assert_eq!(change.left_child_index, 0);
        assert!((change.delta - 0.1).abs() < 1e-9);
        assert_eq!(change.parent_rect, screen);
        assert!(drag.end());
    }
}
