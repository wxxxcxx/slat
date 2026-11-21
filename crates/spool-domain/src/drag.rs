//! Drag gesture selection, drop-zone geometry, and shared drag-gate values.

use crate::{ContainerTree, KeyModifiers, LayoutMemory, NodeId, Point, Rect, Size, WindowId};

pub const DRAG_ARM_DISTANCE: f64 = 8.0;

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
    pub target_rect: Rect,
    pub drop_zone: Rect,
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

/// A fixed-size drop zone centered in a visible window interaction rect. Each
/// axis is clamped independently so the zone never leaves the target window.
pub fn centered_drop_zone(target: Rect, size: Size) -> Rect {
    let width = size.width.max(0.0).min(target.size.width.max(0.0));
    let height = size.height.max(0.0).min(target.size.height.max(0.0));
    Rect::new(
        target.origin.x + (target.size.width - width) / 2.0,
        target.origin.y + (target.size.height - height) / 2.0,
        width,
        height,
    )
}

/// The target leaf under the pointer, using the last visible interaction rect
/// for each window. The source window is excluded so its own container is never
/// a swap target.
pub fn drag_target_at(
    tree: &ContainerTree,
    memory: &LayoutMemory,
    point: Point,
    excluding: WindowId,
    display_frame: Rect,
    screen_bounds: Rect,
    drop_zone_size: Size,
) -> Option<DragTarget> {
    if !display_frame.contains(point) {
        return None;
    }
    let layouts = tree.compute_layout(screen_bounds);
    tree.all_leaves()
        .into_iter()
        .find_map(|(node_id, window_id)| {
            if window_id == excluding {
                return None;
            }
            let container_rect = *layouts.get(&node_id)?;
            let target_rect = memory.interaction_rect(window_id).unwrap_or(container_rect);
            target_rect.contains(point).then(|| DragTarget {
                node_id,
                window_id,
                target_rect,
                drop_zone: centered_drop_zone(target_rect, drop_zone_size),
            })
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragWindowMove {
    Unseen,
    Suppressed,
    Confirmed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DragGesture {
    source: DragSource,
    source_window: Option<WindowId>,
    pointer_down: Point,
    latest_pointer: Point,
    pointer_moved: bool,
    pointer_released: Option<Point>,
    window_move: DragWindowMove,
}

impl DragGesture {
    pub fn begin(source: DragSource, source_window: Option<WindowId>, point: Point) -> Self {
        Self {
            source,
            source_window,
            pointer_down: point,
            latest_pointer: point,
            pointer_moved: false,
            pointer_released: None,
            window_move: DragWindowMove::Unseen,
        }
    }

    pub const fn source(self) -> DragSource {
        self.source
    }

    pub const fn source_window(self) -> Option<WindowId> {
        self.source_window
    }

    pub fn release(&mut self, point: Point) {
        self.update_pointer(point);
        self.pointer_released = Some(point);
    }

    pub const fn released_at(self) -> Option<Point> {
        self.pointer_released
    }

    pub const fn pointer_moved(self) -> bool {
        self.pointer_moved
    }

    pub const fn latest_pointer(self) -> Point {
        self.latest_pointer
    }

    pub fn update_pointer(&mut self, point: Point) {
        self.latest_pointer = point;
        if !self.pointer_moved {
            let dx = point.x - self.pointer_down.x;
            let dy = point.y - self.pointer_down.y;
            self.pointer_moved = dx.hypot(dy) > DRAG_ARM_DISTANCE;
        }
    }

    pub fn note_window_moved(&mut self, window_id: WindowId) {
        if self.source == DragSource::Real && self.source_window == Some(window_id) {
            self.window_move = DragWindowMove::Confirmed;
        }
    }

    pub fn note_suppressed_window_moved(&mut self, window_id: WindowId) {
        if self.source == DragSource::Real
            && self.source_window == Some(window_id)
            && self.window_move == DragWindowMove::Unseen
        {
            self.window_move = DragWindowMove::Suppressed;
        }
    }

    pub const fn window_move_was_suppressed(self) -> bool {
        matches!(self.window_move, DragWindowMove::Suppressed)
    }

    pub fn is_armed(self) -> bool {
        self.source_window.is_some()
            && self.pointer_moved
            && (self.source == DragSource::StandIn || self.window_move == DragWindowMove::Confirmed)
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
        DragGesture, DragSource, SharedDragGate, centered_drop_zone, drag_target_at,
        tiled_window_in_layer_order,
    };
    use crate::{
        ContainerNode, ContainerTree, LayoutConfig, LayoutMemory, LayoutPadding, NodeId, Point,
        Rect, Size, SplitOrientation, WindowId,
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
    fn drop_zone_is_fixed_and_clamps_each_axis_to_the_target() {
        let target = Rect::new(100.0, 200.0, 1000.0, 800.0);
        assert_eq!(
            centered_drop_zone(target, Size::new(320.0, 200.0)),
            Rect::new(440.0, 500.0, 320.0, 200.0)
        );
        let small = Rect::new(10.0, 20.0, 200.0, 300.0);
        assert_eq!(
            centered_drop_zone(small, Size::new(320.0, 200.0)),
            Rect::new(10.0, 70.0, 200.0, 200.0)
        );
    }

    #[test]
    fn target_hit_uses_interaction_rect_and_excludes_source() {
        let (tree, left, right) = two_window_tree();
        let memory = LayoutMemory::default();
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let target = drag_target_at(
            &tree,
            &memory,
            Point::new(750.0, 400.0),
            WindowId(101),
            screen,
            screen,
            Size::new(320.0, 200.0),
        )
        .expect("right leaf is a target");
        assert_eq!(target.node_id, right);
        assert_eq!(target.window_id, WindowId(102));
        assert!(target.drop_zone.contains(Point::new(750.0, 400.0)));
        assert!(
            drag_target_at(
                &tree,
                &memory,
                Point::new(250.0, 400.0),
                WindowId(101),
                screen,
                screen,
                Size::new(320.0, 200.0),
            )
            .is_none()
        );
        assert_eq!(
            tree.find_node(left).unwrap().window_id(),
            Some(WindowId(101))
        );
    }

    #[test]
    fn target_hit_rejects_a_leaf_outside_the_current_display() {
        let (tree, _, _) = two_window_tree();
        let memory = LayoutMemory::default();
        let display = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let screen = Rect::new(0.0, 0.0, 2000.0, 800.0);
        assert!(
            drag_target_at(
                &tree,
                &memory,
                Point::new(1500.0, 400.0),
                WindowId(101),
                display,
                screen,
                Size::new(320.0, 200.0),
            )
            .is_none(),
            "a leaf laid out on another display must not accept the current display's drop"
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
    fn real_drag_requires_pointer_and_window_movement() {
        let mut gesture = DragGesture::begin(
            DragSource::Real,
            Some(WindowId(101)),
            Point::new(100.0, 100.0),
        );
        gesture.update_pointer(Point::new(110.0, 100.0));
        assert!(!gesture.is_armed());
        gesture.note_window_moved(WindowId(101));
        assert!(gesture.is_armed());
    }

    #[test]
    fn a_suppressed_window_move_is_recorded_without_arming_the_drag() {
        let mut gesture = DragGesture::begin(
            DragSource::Real,
            Some(WindowId(101)),
            Point::new(100.0, 100.0),
        );
        gesture.update_pointer(Point::new(150.0, 100.0));
        gesture.note_suppressed_window_moved(WindowId(101));

        assert!(!gesture.is_armed());
        assert!(gesture.window_move_was_suppressed());
    }

    #[test]
    fn real_drag_retains_release_when_source_movement_arrives_after_pointer_up() {
        let mut gesture = DragGesture::begin(
            DragSource::Real,
            Some(WindowId(101)),
            Point::new(100.0, 100.0),
        );
        let release = Point::new(210.0, 160.0);
        gesture.release(release);
        assert!(!gesture.is_armed());
        gesture.note_window_moved(WindowId(101));
        assert!(gesture.is_armed());
        assert_eq!(gesture.released_at(), Some(release));
    }

    #[test]
    fn real_drag_arms_only_beyond_eight_points_from_the_same_source_window() {
        let mut gesture = DragGesture::begin(
            DragSource::Real,
            Some(WindowId(101)),
            Point::new(100.0, 100.0),
        );
        gesture.update_pointer(Point::new(107.9, 100.0));
        gesture.note_window_moved(WindowId(101));
        assert!(
            !gesture.is_armed(),
            "7.9pt must remain below the arm threshold"
        );

        gesture.update_pointer(Point::new(108.0, 100.0));
        assert!(
            !gesture.is_armed(),
            "8pt must remain below the more-than-8pt arm threshold"
        );

        gesture.update_pointer(Point::new(108.1, 100.0));
        assert!(
            gesture.is_armed(),
            "movement beyond 8pt must arm the gesture"
        );

        let mut unrelated = DragGesture::begin(
            DragSource::Real,
            Some(WindowId(101)),
            Point::new(100.0, 100.0),
        );
        unrelated.update_pointer(Point::new(120.0, 100.0));
        unrelated.note_window_moved(WindowId(999));
        assert!(!unrelated.is_armed());
    }

    #[test]
    fn standin_drag_arms_from_pointer_movement_without_a_window_fact() {
        let mut gesture = DragGesture::begin(
            DragSource::StandIn,
            Some(WindowId(101)),
            Point::new(100.0, 100.0),
        );
        gesture.update_pointer(Point::new(107.9, 100.0));
        assert!(
            !gesture.is_armed(),
            "7.9pt must remain below the stand-in arm threshold"
        );

        gesture.update_pointer(Point::new(108.0, 100.0));
        assert!(
            !gesture.is_armed(),
            "8pt must remain below the stand-in arm threshold without a native window-move fact"
        );

        gesture.update_pointer(Point::new(108.1, 100.0));
        assert!(
            gesture.is_armed(),
            "movement beyond 8pt must arm the stand-in without a native window-move fact"
        );

        gesture.note_window_moved(WindowId(999));
        assert!(
            gesture.is_armed(),
            "an unrelated window fact must not disarm a stand-in gesture"
        );
    }

    #[test]
    fn content_drag_without_window_movement_never_arms() {
        let mut gesture = DragGesture::begin(
            DragSource::Real,
            Some(WindowId(101)),
            Point::new(100.0, 100.0),
        );
        gesture.update_pointer(Point::new(500.0, 500.0));
        gesture.note_window_moved(WindowId(999));
        assert!(!gesture.is_armed());
    }
}
