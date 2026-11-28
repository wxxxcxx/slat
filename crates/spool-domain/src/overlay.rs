//! Split-handle geometry and pointer interaction.

use crate::{
    ContainerNode, ContainerTree, InteractionPresentationSpec, NodeId, Point, Rect,
    SlotDragHandlePlacement, SpaceId, SplitOrientation,
};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerCursor {
    Arrow,
    OpenHand,
    ClosedHand,
    HorizontalResize,
    VerticalResize,
}

pub trait InteractionPresenting {
    fn update_slot_drag_handle(&mut self, _placement: Option<SlotDragHandlePlacement>) {}
    /// Presents the Slot Drag Handle that belongs to `space`. `None` means the
    /// Space currently has no focused tiled Slot: the window is hidden but
    /// stays resident, and other Spaces' handles are untouched.
    fn update_slot_drag_handle_for_space(
        &mut self,
        _space: SpaceId,
        placement: Option<SlotDragHandlePlacement>,
    ) {
        self.update_slot_drag_handle(placement);
    }
    fn update_split_handles(&mut self, placements: &[SplitHandlePlacement]);
    fn update_split_handles_for_space(
        &mut self,
        _space: SpaceId,
        placements: &[SplitHandlePlacement],
    ) {
        self.update_split_handles(placements);
    }
    /// Global pause, tiling-off or Stage Manager: clear every overlay's layers
    /// and input shape but keep the windows resident. `retain_split_handle_spaces`
    /// stays the only planned retirement path (the platform still fails closed
    /// by dropping overlays when its private input shape breaks).
    fn clear_interaction_presentation(&mut self) {}
    /// Destroys every interaction window whose Space is not in `spaces`.
    ///
    /// Space switches must pass the Known Space set, never the Visible Space
    /// set: resident handles are hidden and shown by macOS through their Space
    /// collection affinity. An empty set retires every handle, which is the
    /// daemon-stop path.
    fn retain_split_handle_spaces(&mut self, _spaces: &BTreeSet<SpaceId>) {}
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
    pub handle_rect: Rect,
    pub parent_rect: Rect,
    pub available_length: f64,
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
    let layouts = tree.compute_container_layout(screen_bounds);
    let mut placements = Vec::new();
    let presentation = InteractionPresentationSpec::default();
    collect(
        root,
        &layouts,
        presentation.handle_thumb_thickness,
        presentation.handle_thumb_max_length,
        presentation.handle_thumb_fraction,
        &mut placements,
    );
    placements
}

fn collect(
    node: &ContainerNode,
    layouts: &std::collections::HashMap<NodeId, Rect>,
    thickness: f64,
    max_length: f64,
    length_fraction: f64,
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
            let Some(right) = layouts.get(&pair[1].id()).copied() else {
                continue;
            };
            let handle_rect = match orientation {
                SplitOrientation::Horizontal => {
                    let boundary_start = left.origin.y.max(right.origin.y);
                    let boundary_end =
                        (left.origin.y + left.size.height).min(right.origin.y + right.size.height);
                    let length = (boundary_end - boundary_start)
                        .max(0.0)
                        .mul_add(length_fraction, 0.0)
                        .min(max_length);
                    // Container rects tile the parent, so the shared edge is the
                    // midpoint of the two windows' `2 * containerPadding` gap.
                    let center_x = (left.origin.x + left.size.width + right.origin.x) / 2.0;
                    let center_y = (boundary_start + boundary_end) / 2.0;
                    Rect::new(
                        center_x - thickness / 2.0,
                        center_y - length / 2.0,
                        thickness,
                        length,
                    )
                }
                SplitOrientation::Vertical => {
                    let boundary_start = left.origin.x.max(right.origin.x);
                    let boundary_end =
                        (left.origin.x + left.size.width).min(right.origin.x + right.size.width);
                    let length = (boundary_end - boundary_start)
                        .max(0.0)
                        .mul_add(length_fraction, 0.0)
                        .min(max_length);
                    let center_x = (boundary_start + boundary_end) / 2.0;
                    let center_y = (left.origin.y + left.size.height + right.origin.y) / 2.0;
                    Rect::new(
                        center_x - length / 2.0,
                        center_y - thickness / 2.0,
                        length,
                        thickness,
                    )
                }
            };
            placements.push(SplitHandlePlacement {
                split_id: *id,
                left_child_index,
                orientation: *orientation,
                handle_rect,
                parent_rect,
                available_length: match orientation {
                    SplitOrientation::Horizontal => parent_rect.size.width.max(0.0),
                    SplitOrientation::Vertical => parent_rect.size.height.max(0.0),
                },
            });
        }
    }
    for child in children {
        collect(
            child,
            layouts,
            thickness,
            max_length,
            length_fraction,
            placements,
        );
    }
}

pub fn split_handle_at(
    point: Point,
    placements: &[SplitHandlePlacement],
) -> Option<&SplitHandlePlacement> {
    placements
        .iter()
        .find(|placement| placement.handle_rect.contains(point))
}

#[derive(Debug, Default)]
pub struct SplitHandleDrag {
    space_id: Option<SpaceId>,
    active: Option<SplitHandlePlacement>,
    last_point: Option<Point>,
}

impl SplitHandleDrag {
    pub fn begin(
        &mut self,
        space_id: SpaceId,
        point: Point,
        placements: &[SplitHandlePlacement],
    ) -> bool {
        let Some(placement) = split_handle_at(point, placements).cloned() else {
            self.end();
            return false;
        };
        self.space_id = Some(space_id);
        self.active = Some(placement);
        self.last_point = Some(point);
        true
    }

    pub fn drag(&mut self, point: Point) -> Option<SplitHandleDelta> {
        let placement = self.active.as_ref()?;
        let previous = self.last_point.replace(point)?;
        let delta = match placement.orientation {
            SplitOrientation::Horizontal => {
                if placement.available_length <= 0.0 {
                    return None;
                }
                (point.x - previous.x) / placement.available_length
            }
            // CGEvent locations and engine coordinates both grow downward.
            SplitOrientation::Vertical => {
                if placement.available_length <= 0.0 {
                    return None;
                }
                (point.y - previous.y) / placement.available_length
            }
        };
        // A zero delta is a duplicate event or pure perpendicular motion:
        // nothing to apply. Any real delta applies, however small — the
        // cursor projects onto the boundary every tick (票 06), so a
        // magnitude floor here would silently discard slow-drag motion and
        // leave the handle behind the mouse.
        if delta == 0.0 {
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
        self.space_id = None;
        self.last_point = None;
        self.active.take().is_some()
    }

    pub const fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// The current placement of the gesture in `placements`. The frozen
    /// placement is only an identity; geometry always comes from the caller's
    /// fresh placements.
    pub fn current_placement<'a>(
        &self,
        placements: &'a [SplitHandlePlacement],
    ) -> Option<&'a SplitHandlePlacement> {
        let active = self.active.as_ref()?;
        placements.iter().find(|candidate| {
            candidate.split_id == active.split_id
                && candidate.left_child_index == active.left_child_index
                && candidate.orientation == active.orientation
        })
    }

    pub const fn space_id(&self) -> Option<SpaceId> {
        self.space_id
    }

    pub fn is_valid_for(&self, space_id: SpaceId, placements: &[SplitHandlePlacement]) -> bool {
        self.space_id == Some(space_id) && self.current_placement(placements).is_some()
    }

    pub fn cursor(&self) -> Option<PointerCursor> {
        self.active.as_ref().map(PointerCursor::for_handle)
    }
}

#[cfg(test)]
mod tests {
    use super::{PointerCursor, SplitHandleDrag, split_handle_at, split_handle_placements};
    use crate::{
        ContainerNode, ContainerTree, LayoutConfig, LayoutPadding, NodeId, Point, Rect, SpaceId,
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
            space_padding: LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            },
            min_container_size: crate::Size::new(100.0, 100.0),
            ..LayoutConfig::default()
        });
        tree.set_root(Some(root));
        tree
    }

    #[test]
    fn handles_use_one_visible_pill_per_sibling_boundary() {
        let tree = split_tree();
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let handles = split_handle_placements(&tree, screen);
        assert_eq!(handles.len(), 1);
        assert_eq!(handles[0].split_id, NodeId(3));
        assert_eq!(handles[0].left_child_index, 0);
        assert_eq!(handles[0].handle_rect, Rect::new(496.0, 368.0, 8.0, 64.0));
        assert_eq!(
            split_handle_at(Point::new(500.0, 400.0), &handles).map(|handle| handle.split_id),
            Some(NodeId(3))
        );
        assert!(
            split_handle_at(Point::new(500.0, 100.0), &handles).is_none(),
            "the old full-gap hit area must not remain"
        );
    }

    #[test]
    fn horizontal_drag_delta_uses_the_actual_parent_width() {
        let tree = split_tree();
        let screen = Rect::new(0.0, 0.0, 1900.0, 800.0);
        let handles = split_handle_placements(&tree, screen);
        let mut drag = SplitHandleDrag::default();
        assert!(drag.begin(SpaceId(1), Point::new(950.0, 400.0), &handles));
        let change = drag
            .drag(Point::new(1050.0, 400.0))
            .expect("a horizontal drag produces one ratio delta");
        assert!((change.delta - 100.0 / 1900.0).abs() < 1e-9, "{change:?}");
    }

    #[test]
    fn vertical_drag_down_increases_the_top_child_ratio() {
        let mut tree = split_tree();
        tree.set_root(Some(ContainerNode::split(
            NodeId(3),
            SplitOrientation::Vertical,
            vec![
                ContainerNode::leaf(NodeId(1), crate::WindowId(101)),
                ContainerNode::leaf(NodeId(2), crate::WindowId(102)),
            ],
            Some(vec![0.5, 0.5]),
        )));
        let screen = Rect::new(0.0, 0.0, 1900.0, 800.0);
        let handles = split_handle_placements(&tree, screen);
        let mut drag = SplitHandleDrag::default();
        assert!(drag.begin(SpaceId(1), Point::new(950.0, 400.0), &handles));
        let change = drag
            .drag(Point::new(950.0, 500.0))
            .expect("a vertical drag produces one ratio delta");
        assert!((change.delta - (100.0 / 800.0)).abs() < 1e-9, "{change:?}");
        tree.adjust_ratio(
            change.split_id,
            change.left_child_index,
            change.delta,
            tree.config.min_container_size,
            change.parent_rect,
        );
        assert!(
            tree.root().unwrap().ratios()[0] > 0.5,
            "dragging down must enlarge the top child"
        );
    }

    #[test]
    fn split_handle_drag_is_bound_to_its_originating_space() {
        let tree = split_tree();
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let handles = split_handle_placements(&tree, screen);
        let mut drag = SplitHandleDrag::default();
        assert!(drag.begin(SpaceId(7), Point::new(500.0, 400.0), &handles));
        assert_eq!(drag.space_id(), Some(SpaceId(7)));
        assert!(drag.is_valid_for(SpaceId(7), &handles));
        assert!(!drag.is_valid_for(SpaceId(8), &handles));
        assert!(drag.end());
        assert_eq!(drag.space_id(), None);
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
        assert!(drag.begin(SpaceId(1), Point::new(500.0, 400.0), &handles));
        let change = drag
            .drag(Point::new(600.0, 400.0))
            .expect("a horizontal drag produces one ratio delta");
        assert_eq!(change.split_id, NodeId(3));
        assert_eq!(change.left_child_index, 0);
        assert!((change.delta - 100.0 / 1000.0).abs() < 1e-9);
        assert_eq!(change.parent_rect, screen);
        assert!(drag.end());
    }

    /// 票 06: a tick whose axis delta is real but tiny still produces its
    /// delta — the cursor projects onto the boundary every tick, so the
    /// handle never falls behind on slow drags. Only a zero delta (a
    /// duplicate event or pure perpendicular motion) is a no-op.
    #[test]
    fn sub_threshold_drag_ticks_keep_tracking_the_cursor() {
        let tree = split_tree();
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let handles = split_handle_placements(&tree, screen);
        let mut drag = SplitHandleDrag::default();
        assert!(drag.begin(SpaceId(1), Point::new(500.0, 400.0), &handles));
        // available_length is 1000, so 0.5pt per tick is well under any
        // magnitude floor; the old `|delta| <= 0.001` dropped every tick
        // and froze the handle while the cursor moved.
        let mut expected_x = 500.0;
        for tick in 1..=20u32 {
            expected_x += 0.5;
            let change = drag
                .drag(Point::new(expected_x, 400.0))
                .expect("a sub-threshold tick still produces its ratio delta");
            assert!(
                (change.delta - 0.0005).abs() < 1e-9,
                "tick {tick}: {change:?}"
            );
        }
        // Pure perpendicular motion carries no boundary delta: still a no-op.
        assert!(drag.drag(Point::new(expected_x, 450.0)).is_none());
    }
}
