//! Focus ownership, navigation commands, hit testing, and backdrop placement.

use crate::legacy::{NodeId, Point, Rect};
use slat_core::ContainerTree;
pub use slat_core::{FocusCommand, FocusDirection, FocusOwner};

/// Redraw a surface only when it moved, or when the platform window is not
/// visible yet.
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

#[cfg(test)]
mod tests {
    use super::{FocusCommand, FocusOwner, container_under_point, needs_placement};
    use crate::legacy::{LogicalWindowId, NodeId, Point, Rect};
    use slat_core::{ContainerNode, ContainerTree, SplitOrientation};
    use slat_core::{LayoutConfig, LayoutPadding};

    fn tree() -> (ContainerTree, NodeId, NodeId, NodeId) {
        let leaf_a = ContainerNode::leaf(NodeId(1), LogicalWindowId(1));
        let leaf_b = ContainerNode::leaf(NodeId(2), LogicalWindowId(2));
        let root = ContainerNode::split(
            NodeId(3),
            SplitOrientation::Horizontal,
            vec![leaf_a.clone(), leaf_b.clone()],
            None,
        );
        let mut tree = ContainerTree::new(LayoutConfig {
            space_padding: LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            },
            ..LayoutConfig::default()
        });
        tree.set_root(Some(root));
        tree.set_focused_node(Some(leaf_a.id()));
        (tree, leaf_a.id(), leaf_b.id(), NodeId(3))
    }

    #[test]
    fn focus_owner_is_one_exhaustive_layer_value() {
        let tiling = FocusOwner::Tiling(LogicalWindowId(11));
        let floating = FocusOwner::Floating(LogicalWindowId(42));
        assert_eq!(tiling.tiling_window_id(), Some(LogicalWindowId(11)));
        assert_eq!(tiling.floating_window_id(), None);
        assert_eq!(floating.tiling_window_id(), None);
        assert_eq!(floating.floating_window_id(), Some(LogicalWindowId(42)));
        assert!(floating.is_floating());
        assert_eq!(FocusOwner::None.tiling_window_id(), None);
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
            ("next", FocusCommand::Next),
            ("n", FocusCommand::Next),
            ("prev", FocusCommand::Prev),
            ("floating", FocusCommand::Floating),
            ("float", FocusCommand::Floating),
            ("tiling", FocusCommand::Tiling),
            ("tile", FocusCommand::Tiling),
            ("toggleLayer", FocusCommand::ToggleLayer),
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
            space_padding: LayoutPadding {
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
