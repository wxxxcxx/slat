//! Drag gesture selection and shared drag-gate values.

use crate::{ContainerTree, KeyModifiers, NodeId, Point, Rect, WindowId, container_under_point};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerOrigin {
    Global,
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerEvent {
    MouseDown {
        modifiers: KeyModifiers,
        origin: PointerOrigin,
        point: Point,
    },
    MouseDragged {
        origin: PointerOrigin,
        point: Point,
    },
    MouseMoved {
        origin: PointerOrigin,
        point: Point,
    },
    MouseUp {
        origin: PointerOrigin,
        point: Point,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragSource {
    Real,
    StandIn,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DragTarget {
    pub node_id: NodeId,
    pub window_id: WindowId,
    pub rect: Rect,
}

/// Resolves the front-to-back WindowServer result to the first window that is a
/// member of the current container tree. Spool surfaces, floats, and unrelated
/// windows are skipped because they have no leaf in this tree.
pub fn tiled_window_in_layer_order(
    layer_order: &[WindowId],
    tree: &ContainerTree,
) -> Option<WindowId> {
    layer_order
        .iter()
        .copied()
        .find(|window_id| tree.find_leaf(*window_id).is_some())
}

/// The drop target under the pointer. This deliberately delegates the leaf hit
/// test to focus navigation's single implementation, then excludes dragging
/// back onto the source slot.
pub fn container_under(
    tree: &ContainerTree,
    point: Point,
    excluding: WindowId,
    display_frame: Rect,
    screen_bounds: Rect,
) -> Option<DragTarget> {
    let node_id = container_under_point(tree, point, display_frame, screen_bounds)?;
    let (_, window_id) = tree
        .all_leaves()
        .into_iter()
        .find(|(candidate, _)| *candidate == node_id)?;
    if window_id == excluding {
        return None;
    }
    let rect = *tree.compute_layout(screen_bounds).get(&node_id)?;
    Some(DragTarget {
        node_id,
        window_id,
        rect,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragGesture {
    source: DragSource,
    source_window: Option<WindowId>,
    pressed_modifiers: KeyModifiers,
    armed: bool,
}

impl DragGesture {
    pub fn begin(
        source: DragSource,
        source_window: Option<WindowId>,
        pressed_modifiers: KeyModifiers,
    ) -> Self {
        let armed = source_window.is_some() && pressed_modifiers == KeyModifiers::OPTION;
        Self {
            source,
            source_window,
            pressed_modifiers,
            armed,
        }
    }

    pub const fn source(self) -> DragSource {
        self.source
    }

    pub const fn source_window(self) -> Option<WindowId> {
        self.source_window
    }

    pub const fn pressed_modifiers(self) -> KeyModifiers {
        self.pressed_modifiers
    }

    pub const fn is_armed(self) -> bool {
        self.armed
    }
}

/// The two drag producers share one reconciliation gate. Ending either source
/// removes only its half; the gate remains closed until both are gone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SharedDragGate {
    real: bool,
    standin: bool,
}

impl SharedDragGate {
    pub fn begin(&mut self, source: DragSource) {
        match source {
            DragSource::Real => self.real = true,
            DragSource::StandIn => self.standin = true,
        }
    }

    pub fn end(&mut self, source: DragSource) {
        match source {
            DragSource::Real => self.real = false,
            DragSource::StandIn => self.standin = false,
        }
    }

    pub const fn is_closed(self) -> bool {
        self.real || self.standin
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DragGesture, DragSource, SharedDragGate, container_under, tiled_window_in_layer_order,
    };
    use crate::{
        ContainerNode, ContainerTree, LayoutConfig, LayoutPadding, NodeId, Point, Rect,
        SplitOrientation, WindowId,
    };

    fn two_window_tree() -> (ContainerTree, NodeId, NodeId) {
        let left = ContainerNode::leaf(NodeId(1), WindowId(101));
        let right = ContainerNode::leaf(NodeId(2), WindowId(102));
        let root = ContainerNode::split(
            NodeId(3),
            SplitOrientation::Horizontal,
            vec![left.clone(), right.clone()],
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
            ..LayoutConfig::default()
        });
        tree.set_root(Some(root));
        (tree, left.id(), right.id())
    }

    #[test]
    fn layer_order_chooses_the_first_tree_member_and_ignores_surfaces() {
        let (tree, _, _) = two_window_tree();
        assert_eq!(
            tiled_window_in_layer_order(
                &[
                    WindowId(9001),
                    WindowId(202),
                    WindowId(303),
                    WindowId(102),
                    WindowId(101),
                ],
                &tree,
            ),
            Some(WindowId(102))
        );
    }

    #[test]
    fn container_hit_excludes_the_source_and_gap() {
        let (tree, left, right) = two_window_tree();
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        assert_eq!(
            container_under(
                &tree,
                Point::new(200.0, 400.0),
                WindowId(102),
                screen,
                screen,
            )
            .map(|hit| hit.node_id),
            Some(left)
        );
        assert!(
            container_under(
                &tree,
                Point::new(200.0, 400.0),
                WindowId(101),
                screen,
                screen,
            )
            .is_none()
        );
        assert!(
            container_under(
                &tree,
                Point::new(500.0, 400.0),
                WindowId(101),
                screen,
                screen,
            )
            .is_none()
        );
        assert_eq!(
            tree.find_node(right).unwrap().window_id(),
            Some(WindowId(102))
        );
    }

    #[test]
    fn shared_gate_does_not_open_while_either_drag_remains() {
        let mut gate = SharedDragGate::default();
        gate.begin(DragSource::Real);
        gate.begin(DragSource::StandIn);
        gate.end(DragSource::Real);
        assert!(gate.is_closed());
        gate.end(DragSource::StandIn);
        assert!(!gate.is_closed());
    }

    #[test]
    fn modifiers_are_latched_from_mouse_down_and_require_a_tree_source() {
        let gesture = DragGesture::begin(
            DragSource::Real,
            Some(WindowId(101)),
            crate::KeyModifiers::OPTION,
        );
        assert!(gesture.is_armed());
        assert_eq!(gesture.pressed_modifiers(), crate::KeyModifiers::OPTION);
        assert!(
            !DragGesture::begin(DragSource::Real, None, crate::KeyModifiers::OPTION,).is_armed()
        );
        for modifiers in [
            crate::KeyModifiers::COMMAND,
            crate::KeyModifiers::COMMAND | crate::KeyModifiers::OPTION,
            crate::KeyModifiers::OPTION | crate::KeyModifiers::SHIFT,
            crate::KeyModifiers::empty(),
        ] {
            assert!(
                !DragGesture::begin(DragSource::Real, Some(WindowId(101)), modifiers).is_armed()
            );
        }
    }
}
