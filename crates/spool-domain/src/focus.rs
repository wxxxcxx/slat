//! Focus ownership, navigation commands, hit testing, and backdrop placement.

use crate::{ContainerTree, NodeId, Point, Rect, WindowId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FocusDirection {
    Left,
    Right,
    Up,
    Down,
}

impl FocusDirection {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Up => "up",
            Self::Down => "down",
        }
    }

    pub const fn is_before(self) -> bool {
        matches!(self, Self::Left | Self::Up)
    }

    pub const fn orientation(self) -> crate::SplitOrientation {
        match self {
            Self::Left | Self::Right => crate::SplitOrientation::Horizontal,
            Self::Up | Self::Down => crate::SplitOrientation::Vertical,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusOwner {
    Tiling(NodeId),
    Floating(WindowId),
    None,
}

impl FocusOwner {
    pub const fn tiling_node_id(self) -> Option<NodeId> {
        match self {
            Self::Tiling(node_id) => Some(node_id),
            Self::Floating(_) | Self::None => None,
        }
    }

    pub const fn floating_window_id(self) -> Option<WindowId> {
        match self {
            Self::Floating(window_id) => Some(window_id),
            Self::Tiling(_) | Self::None => None,
        }
    }

    pub const fn is_floating(self) -> bool {
        matches!(self, Self::Floating(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusCommand {
    Left,
    Right,
    Up,
    Down,
    Parent,
    Child,
    Next,
    Prev,
    Floating,
    Tiling,
}

impl FocusCommand {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "left" | "h" => Some(Self::Left),
            "right" | "l" => Some(Self::Right),
            "up" | "k" => Some(Self::Up),
            "down" | "j" => Some(Self::Down),
            "parent" | "p" => Some(Self::Parent),
            "child" | "c" => Some(Self::Child),
            "next" | "n" => Some(Self::Next),
            "prev" => Some(Self::Prev),
            "floating" | "float" => Some(Self::Floating),
            "tiling" | "tile" => Some(Self::Tiling),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Up => "up",
            Self::Down => "down",
            Self::Parent => "parent",
            Self::Child => "child",
            Self::Next => "next",
            Self::Prev => "prev",
            Self::Floating => "floating",
            Self::Tiling => "tiling",
        }
    }

    pub const fn direction(self) -> Option<FocusDirection> {
        match self {
            Self::Left => Some(FocusDirection::Left),
            Self::Right => Some(FocusDirection::Right),
            Self::Up => Some(FocusDirection::Up),
            Self::Down => Some(FocusDirection::Down),
            Self::Parent
            | Self::Child
            | Self::Next
            | Self::Prev
            | Self::Floating
            | Self::Tiling => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusBackdropPlacement {
    pub node_id: NodeId,
    pub container_rect: Rect,
    pub bubble_rect: Rect,
    pub corner_radius: f64,
}

impl FocusBackdropPlacement {
    pub fn for_tree(
        tree: &ContainerTree,
        owner: FocusOwner,
        enabled: bool,
        screen_bounds: Rect,
    ) -> Option<Self> {
        if !enabled {
            return None;
        }
        let node_id = owner.tiling_node_id()?;
        let container_rect = *tree.compute_layout(screen_bounds).get(&node_id)?;
        let spread = tree.config.backdrop_spread;
        Some(Self {
            node_id,
            container_rect,
            bubble_rect: Rect::new(
                container_rect.origin.x - spread,
                container_rect.origin.y - spread,
                container_rect.size.width + spread * 2.0,
                container_rect.size.height + spread * 2.0,
            ),
            corner_radius: tree.config.window_corner_radius + spread,
        })
    }
}

pub fn needs_placement(current: Option<Rect>, is_visible: bool, next: Rect) -> bool {
    !is_visible || current != Some(next)
}

pub fn container_under_point(
    tree: &ContainerTree,
    point: Point,
    display_frame: Rect,
    screen_bounds: Rect,
) -> Option<NodeId> {
    if !display_frame.contains(point) {
        return None;
    }
    let layouts = tree.compute_layout(screen_bounds);
    tree.all_leaves().into_iter().find_map(|(node_id, _)| {
        layouts
            .get(&node_id)
            .filter(|rect| rect.contains(point))
            .map(|_| node_id)
    })
}

pub trait FocusBackdropPresenting {
    /// Hides every bubble when `space` and `placement` are both `None`.
    fn present(&mut self, space: Option<crate::SpaceId>, placement: Option<FocusBackdropPlacement>);
}

#[cfg(test)]
mod tests {
    use super::{
        FocusBackdropPlacement, FocusCommand, FocusOwner, container_under_point, needs_placement,
    };
    use crate::{
        ContainerNode, ContainerTree, LayoutConfig, LayoutPadding, NodeId, Point, Rect,
        SplitOrientation, WindowId,
    };

    fn tree() -> (ContainerTree, NodeId, NodeId, NodeId) {
        let leaf_a = ContainerNode::leaf(NodeId(1), WindowId(1));
        let leaf_b = ContainerNode::leaf(NodeId(2), WindowId(2));
        let root = ContainerNode::split(
            NodeId(3),
            SplitOrientation::Horizontal,
            vec![leaf_a.clone(), leaf_b.clone()],
            None,
        );
        let mut tree = ContainerTree::new(LayoutConfig {
            padding: LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            },
            gap: 0.0,
            backdrop_spread: 6.0,
            ..LayoutConfig::default()
        });
        tree.set_root(Some(root));
        tree.set_focused_node(Some(leaf_a.id()));
        (tree, leaf_a.id(), leaf_b.id(), NodeId(3))
    }

    #[test]
    fn focus_owner_is_one_exhaustive_layer_value() {
        let tiling = FocusOwner::Tiling(NodeId(11));
        let floating = FocusOwner::Floating(WindowId(42));
        assert_eq!(tiling.tiling_node_id(), Some(NodeId(11)));
        assert_eq!(tiling.floating_window_id(), None);
        assert_eq!(floating.tiling_node_id(), None);
        assert_eq!(floating.floating_window_id(), Some(WindowId(42)));
        assert!(floating.is_floating());
        assert_eq!(FocusOwner::None.tiling_node_id(), None);
        assert_eq!(FocusOwner::None.floating_window_id(), None);
        assert_ne!(tiling, floating);
    }

    #[test]
    fn focus_commands_accept_the_swift_aliases_and_reject_unknown_words() {
        for (word, command) in [
            ("left", FocusCommand::Left),
            ("h", FocusCommand::Left),
            ("right", FocusCommand::Right),
            ("l", FocusCommand::Right),
            ("up", FocusCommand::Up),
            ("k", FocusCommand::Up),
            ("down", FocusCommand::Down),
            ("j", FocusCommand::Down),
            ("parent", FocusCommand::Parent),
            ("p", FocusCommand::Parent),
            ("child", FocusCommand::Child),
            ("c", FocusCommand::Child),
            ("next", FocusCommand::Next),
            ("n", FocusCommand::Next),
            ("prev", FocusCommand::Prev),
            ("floating", FocusCommand::Floating),
            ("float", FocusCommand::Floating),
            ("tiling", FocusCommand::Tiling),
            ("tile", FocusCommand::Tiling),
        ] {
            assert_eq!(FocusCommand::parse(word), Some(command));
            assert_eq!(
                FocusCommand::parse(&word.to_ascii_uppercase()),
                Some(command)
            );
        }
        assert_eq!(FocusCommand::parse("diagonal"), None);
    }

    #[test]
    fn click_hit_testing_uses_only_leaf_layouts_and_the_target_display_frame() {
        let (tree, leaf_a, leaf_b, root) = tree();
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        assert_eq!(
            container_under_point(&tree, Point::new(200.0, 400.0), screen, screen),
            Some(leaf_a)
        );
        assert_eq!(
            container_under_point(&tree, Point::new(700.0, 400.0), screen, screen),
            Some(leaf_b)
        );
        let padding_tree = ContainerTree::new(LayoutConfig {
            padding: LayoutPadding {
                top: 12.0,
                bottom: 12.0,
                left: 12.0,
                right: 12.0,
            },
            ..LayoutConfig::default()
        });
        assert_eq!(
            container_under_point(&padding_tree, Point::new(2.0, 2.0), screen, screen),
            None
        );
        let other_display = Rect::new(2000.0, 0.0, 1000.0, 800.0);
        assert_eq!(
            container_under_point(&tree, Point::new(200.0, 400.0), other_display, screen),
            None
        );
        assert_eq!(tree.descend_focused(tree.find_node(root).unwrap()), leaf_a);
    }

    #[test]
    fn backdrop_placement_tracks_the_focused_split_or_leaf_and_hides_without_tiling_owner() {
        let (tree, leaf_a, _, root) = tree();
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let leaf_placement =
            FocusBackdropPlacement::for_tree(&tree, FocusOwner::Tiling(leaf_a), true, screen)
                .expect("a focused tiling leaf has a bubble");
        assert_eq!(leaf_placement.node_id, leaf_a);
        assert_eq!(
            leaf_placement.container_rect,
            Rect::new(0.0, 0.0, 500.0, 800.0)
        );
        assert_eq!(
            leaf_placement.bubble_rect,
            Rect::new(-6.0, -6.0, 512.0, 812.0)
        );
        assert_eq!(leaf_placement.corner_radius, 16.0);

        let split_placement =
            FocusBackdropPlacement::for_tree(&tree, FocusOwner::Tiling(root), true, screen)
                .expect("focus parent wraps the focused split");
        assert_eq!(split_placement.container_rect, screen);
        assert_eq!(
            split_placement.bubble_rect,
            Rect::new(-6.0, -6.0, 1012.0, 812.0)
        );

        assert_eq!(
            FocusBackdropPlacement::for_tree(
                &tree,
                FocusOwner::Floating(WindowId(99)),
                true,
                screen,
            ),
            None
        );
        assert_eq!(
            FocusBackdropPlacement::for_tree(&tree, FocusOwner::None, true, screen),
            None
        );
        assert_eq!(
            FocusBackdropPlacement::for_tree(&tree, FocusOwner::Tiling(leaf_a), false, screen),
            None
        );
    }

    #[test]
    fn backdrop_redraw_is_skipped_only_when_visible_and_already_placed() {
        let rect = Rect::new(6.0, 6.0, 948.0, 588.0);
        assert!(needs_placement(None, true, rect));
        assert!(needs_placement(Some(rect), false, rect));
        assert!(!needs_placement(Some(rect), true, rect));
        assert!(needs_placement(
            Some(rect),
            true,
            Rect::new(7.0, 6.0, 948.0, 588.0)
        ));
    }
}
