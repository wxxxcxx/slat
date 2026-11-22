//! Slot Drag snapshots and target resolution.
//!
//! Slot Drag is separate from native window dragging. A gesture begins only
//! from the Spool-owned handle on the focused tiled Slot, then resolves targets
//! exclusively against the candidate slots frozen at MouseDown.

use crate::{
    ContainerTree, FocusOwner, InteractionPresentationSpec, LayoutMemory, Point, Rect,
    SlotDragFeedback, SlotDragFeedbackKind, SlotProfile, SpaceId, WindowId,
};

#[derive(Debug, Clone, PartialEq)]
pub struct SlotDragTarget {
    pub slot: usize,
    pub window_id: WindowId,
    pub slot_rect: Rect,
    pub interaction_rect: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotDragWindowRect {
    pub window_id: WindowId,
    pub rect: Rect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SlotDragHandlePlacement {
    pub space_id: SpaceId,
    pub source_slot: usize,
    pub source_window: WindowId,
    pub slot_rect: Rect,
    pub handle_rect: Rect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SlotDragContext<'a> {
    pub space_id: SpaceId,
    pub tree: &'a ContainerTree,
    pub memory: &'a LayoutMemory,
    pub focus_owner: FocusOwner,
    pub profile: &'a SlotProfile,
    pub screen_bounds: Rect,
    pub presentation: InteractionPresentationSpec,
    pub windows_front_to_back: &'a [SlotDragWindowRect],
}

#[derive(Debug, Clone, PartialEq)]
pub struct SlotDragState {
    space_id: SpaceId,
    source: SlotDragTarget,
    chain: Vec<WindowId>,
    profile: SlotProfile,
    targets: Vec<SlotDragTarget>,
    windows_front_to_back: Vec<SlotDragWindowRect>,
}

impl SlotDragState {
    pub fn begin(point: Point, context: SlotDragContext<'_>) -> Option<Self> {
        let layouts = context.tree.compute_layout(context.screen_bounds);
        let source = source_slot_placement(
            context.tree,
            context.focus_owner,
            &layouts,
            context.presentation,
        )?;
        if !source.handle_rect.contains(point) {
            return None;
        }
        let leaves = context.tree.all_leaves();

        let targets = leaves
            .iter()
            .enumerate()
            .filter(|(slot, _)| *slot != source.source_slot)
            .filter_map(|(slot, (node_id, window_id))| {
                let slot_rect = *layouts.get(node_id)?;
                Some(SlotDragTarget {
                    slot,
                    window_id: *window_id,
                    slot_rect,
                    interaction_rect: context
                        .memory
                        .interaction_rect(*window_id)
                        .unwrap_or(slot_rect),
                })
            })
            .collect::<Vec<_>>();

        Some(Self {
            space_id: context.space_id,
            source: SlotDragTarget {
                slot: source.source_slot,
                window_id: source.source_window,
                slot_rect: source.slot_rect,
                interaction_rect: context
                    .memory
                    .interaction_rect(source.source_window)
                    .unwrap_or(source.slot_rect),
            },
            chain: context.tree.all_window_ids(),
            profile: context.profile.clone(),
            targets,
            windows_front_to_back: context.windows_front_to_back.to_vec(),
        })
    }

    pub fn handle_placement(
        space_id: SpaceId,
        tree: &ContainerTree,
        focus_owner: FocusOwner,
        screen_bounds: Rect,
        presentation: InteractionPresentationSpec,
    ) -> Option<SlotDragHandlePlacement> {
        let layouts = tree.compute_layout(screen_bounds);
        let source = source_slot_placement(tree, focus_owner, &layouts, presentation)?;
        Some(SlotDragHandlePlacement {
            space_id,
            source_slot: source.source_slot,
            source_window: source.source_window,
            slot_rect: source.slot_rect,
            handle_rect: source.handle_rect,
        })
    }

    pub fn source_window(&self) -> WindowId {
        self.source.window_id
    }

    pub const fn space_id(&self) -> SpaceId {
        self.space_id
    }

    pub fn target_at(&self, point: Point) -> Option<SlotDragTarget> {
        let target = self
            .targets
            .iter()
            .find(|target| target.interaction_rect.contains(point))?;
        let target_depth = self
            .windows_front_to_back
            .iter()
            .position(|window| window.window_id == target.window_id)
            .unwrap_or(self.windows_front_to_back.len());
        if self.windows_front_to_back[..target_depth]
            .iter()
            .any(|window| window.rect.contains(point))
        {
            return None;
        }
        Some(target.clone())
    }

    pub fn target_slot(&self, point: Point) -> Option<usize> {
        self.target_at(point).map(|target| target.slot)
    }

    pub fn feedback(&self, hovered_slot: Option<usize>) -> Vec<SlotDragFeedback> {
        let source = SlotDragFeedback {
            slot: self.source.slot,
            rect: self.source.slot_rect,
            kind: SlotDragFeedbackKind::Source,
        };
        let mut feedback = Vec::with_capacity(self.targets.len() + 1);
        feedback.push(source);
        feedback.extend(self.targets.iter().map(|target| SlotDragFeedback {
            slot: target.slot,
            rect: target.slot_rect,
            kind: if hovered_slot == Some(target.slot) {
                SlotDragFeedbackKind::ActiveTarget
            } else {
                SlotDragFeedbackKind::Target
            },
        }));
        feedback
    }

    pub fn feedback_at(&self, point: Option<Point>) -> Vec<SlotDragFeedback> {
        self.feedback(point.and_then(|point| self.target_slot(point)))
    }

    pub fn tracks_window(&self, window_id: WindowId) -> bool {
        self.chain.contains(&window_id)
    }

    pub fn is_valid(&self, space_id: SpaceId, tree: &ContainerTree, profile: &SlotProfile) -> bool {
        self.space_id == space_id && self.chain == tree.all_window_ids() && &self.profile == profile
    }
}

struct SourceSlotPlacement {
    source_slot: usize,
    source_window: WindowId,
    slot_rect: Rect,
    handle_rect: Rect,
}

fn source_slot_placement(
    tree: &ContainerTree,
    focus_owner: FocusOwner,
    layouts: &std::collections::HashMap<crate::NodeId, Rect>,
    presentation: InteractionPresentationSpec,
) -> Option<SourceSlotPlacement> {
    let source_window = focus_owner.tiling_window_id()?;
    let leaves = tree.all_leaves();
    let source_slot = leaves
        .iter()
        .position(|(_, window_id)| *window_id == source_window)?;
    let (source_node, _) = leaves[source_slot];
    let slot_rect = *layouts.get(&source_node)?;
    Some(SourceSlotPlacement {
        source_slot,
        source_window,
        slot_rect,
        handle_rect: handle_rect(slot_rect, presentation.slot_drag_handle),
    })
}

fn handle_rect(slot_rect: Rect, presentation: crate::SlotDragHandlePresentationSpec) -> Rect {
    let width = presentation
        .width
        .max(0.0)
        .min(slot_rect.size.width.max(0.0));
    let height = presentation
        .height
        .max(0.0)
        .min(slot_rect.size.height.max(0.0));
    let maximum_y = (slot_rect.origin.y + slot_rect.size.height - height).max(slot_rect.origin.y);
    Rect::new(
        slot_rect.origin.x + (slot_rect.size.width - width) / 2.0,
        (slot_rect.origin.y + presentation.top_inset).min(maximum_y),
        width,
        height,
    )
}

#[cfg(test)]
mod tests {
    use super::SlotDragState;
    use crate::{
        ContainerNode, ContainerTree, FocusOwner, InteractionPresentationSpec, LayoutConfig,
        LayoutMemory, NodeId, Point, Rect, SlotProfile, SpaceId, SplitOrientation, WindowId,
    };

    fn tree() -> ContainerTree {
        let root = ContainerNode::split(
            NodeId(10),
            SplitOrientation::Horizontal,
            vec![
                ContainerNode::leaf(NodeId(1), WindowId(1)),
                ContainerNode::leaf(NodeId(2), WindowId(2)),
                ContainerNode::leaf(NodeId(3), WindowId(3)),
            ],
            Some(vec![1.0, 1.0, 1.0]),
        );
        let mut tree = ContainerTree::new(LayoutConfig {
            gap: 0.0,
            ..LayoutConfig::default()
        });
        tree.set_root(Some(root));
        tree
    }

    fn profile() -> SlotProfile {
        SlotProfile::from_ratios(vec![0.4, 0.6]).unwrap()
    }

    #[test]
    fn handle_placement_belongs_only_to_the_focused_tiled_slot() {
        let tree = tree();
        let bounds = Rect::new(0.0, 0.0, 900.0, 600.0);
        let handle = SlotDragState::handle_placement(
            SpaceId(7),
            &tree,
            FocusOwner::Tiling(WindowId(2)),
            bounds,
            InteractionPresentationSpec::default(),
        )
        .expect("a focused tiled window has a handle");
        assert_eq!(handle.source_slot, 1);
        assert_eq!(handle.source_window, WindowId(2));
        assert!(
            (handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0
                - (handle.slot_rect.origin.x + handle.slot_rect.size.width / 2.0))
                .abs()
                < 1e-9
        );

        assert!(
            SlotDragState::handle_placement(
                SpaceId(7),
                &tree,
                FocusOwner::Floating(WindowId(2)),
                bounds,
                InteractionPresentationSpec::default(),
            )
            .is_none()
        );
    }

    #[test]
    fn only_the_handle_starts_and_the_source_slot_is_not_a_target() {
        let tree = tree();
        let bounds = Rect::new(0.0, 0.0, 900.0, 600.0);
        let memory = LayoutMemory::default();
        let presentation = InteractionPresentationSpec::default();
        let handle = SlotDragState::handle_placement(
            SpaceId(7),
            &tree,
            FocusOwner::Tiling(WindowId(2)),
            bounds,
            presentation,
        )
        .unwrap();
        let handle_center = Point::new(
            handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
            handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
        );

        assert!(
            SlotDragState::begin(
                Point::new(450.0, 300.0),
                crate::SlotDragContext {
                    space_id: SpaceId(7),
                    tree: &tree,
                    memory: &memory,
                    focus_owner: FocusOwner::Tiling(WindowId(2)),
                    profile: &profile(),
                    screen_bounds: bounds,
                    presentation,
                    windows_front_to_back: &[],
                },
            )
            .is_none(),
            "a titlebar/content press outside the handle must not start Slot Drag"
        );

        let state = SlotDragState::begin(
            handle_center,
            crate::SlotDragContext {
                space_id: SpaceId(7),
                tree: &tree,
                memory: &memory,
                focus_owner: FocusOwner::Tiling(WindowId(2)),
                profile: &profile(),
                screen_bounds: bounds,
                presentation,
                windows_front_to_back: &[],
            },
        )
        .expect("the focused Slot handle starts Slot Drag");
        assert_eq!(state.target_slot(Point::new(150.0, 300.0)), Some(0));
        assert_eq!(state.target_slot(Point::new(750.0, 300.0)), Some(2));
        assert_eq!(state.target_slot(Point::new(450.0, 300.0)), None);
        assert_eq!(state.target_slot(Point::new(450.0, 700.0)), None);

        let idle = state.feedback(None);
        assert_eq!(idle.len(), 3, "source plus both other Slots stay visible");
        assert!(idle.iter().any(|feedback| {
            feedback.slot == 1 && feedback.kind == crate::SlotDragFeedbackKind::Source
        }));
        assert_eq!(
            idle.iter()
                .filter(|feedback| feedback.kind == crate::SlotDragFeedbackKind::Target)
                .count(),
            2
        );
        assert!(
            idle.iter()
                .all(|feedback| feedback.kind != crate::SlotDragFeedbackKind::ActiveTarget)
        );

        let hovered = state.feedback_at(Some(Point::new(150.0, 300.0)));
        assert!(hovered.iter().any(|feedback| {
            feedback.slot == 0 && feedback.kind == crate::SlotDragFeedbackKind::ActiveTarget
        }));
        let invalid = state.feedback_at(Some(Point::new(450.0, 300.0)));
        assert!(
            invalid
                .iter()
                .all(|feedback| feedback.kind != crate::SlotDragFeedbackKind::ActiveTarget),
            "the source Slot and empty space never gain a drop-active state"
        );
    }

    #[test]
    fn frontmost_non_tiled_window_masks_the_target_but_background_occluders_do_not() {
        let tree = tree();
        let bounds = Rect::new(0.0, 0.0, 900.0, 600.0);
        let memory = LayoutMemory::default();
        let presentation = InteractionPresentationSpec::default();
        let handle = SlotDragState::handle_placement(
            SpaceId(7),
            &tree,
            FocusOwner::Tiling(WindowId(2)),
            bounds,
            presentation,
        )
        .unwrap();
        let point = Point::new(
            handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
            handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
        );
        let target_rect = Rect::new(600.0, 0.0, 300.0, 600.0);
        let front = [
            crate::SlotDragWindowRect {
                window_id: WindowId(9),
                rect: target_rect,
            },
            crate::SlotDragWindowRect {
                window_id: WindowId(3),
                rect: target_rect,
            },
        ];
        let state = SlotDragState::begin(
            point,
            crate::SlotDragContext {
                space_id: SpaceId(7),
                tree: &tree,
                memory: &memory,
                focus_owner: FocusOwner::Tiling(WindowId(2)),
                profile: &profile(),
                screen_bounds: bounds,
                presentation,
                windows_front_to_back: &front,
            },
        )
        .unwrap();
        assert_eq!(state.target_slot(Point::new(150.0, 300.0)), Some(0));
        assert_eq!(state.target_slot(Point::new(750.0, 300.0)), None);

        let behind = [
            crate::SlotDragWindowRect {
                window_id: WindowId(3),
                rect: target_rect,
            },
            crate::SlotDragWindowRect {
                window_id: WindowId(9),
                rect: target_rect,
            },
        ];
        let state = SlotDragState::begin(
            point,
            crate::SlotDragContext {
                space_id: SpaceId(7),
                tree: &tree,
                memory: &memory,
                focus_owner: FocusOwner::Tiling(WindowId(2)),
                profile: &profile(),
                screen_bounds: bounds,
                presentation,
                windows_front_to_back: &behind,
            },
        )
        .unwrap();
        assert_eq!(
            state.target_slot(Point::new(750.0, 300.0)),
            Some(2),
            "an occluder behind the target Slot must not block it"
        );
    }

    #[test]
    fn snapshot_invalidates_on_space_chain_or_profile_change() {
        let tree = tree();
        let bounds = Rect::new(0.0, 0.0, 900.0, 600.0);
        let memory = LayoutMemory::default();
        let presentation = InteractionPresentationSpec::default();
        let handle = SlotDragState::handle_placement(
            SpaceId(7),
            &tree,
            FocusOwner::Tiling(WindowId(2)),
            bounds,
            presentation,
        )
        .unwrap();
        let point = Point::new(
            handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
            handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
        );
        let state = SlotDragState::begin(
            point,
            crate::SlotDragContext {
                space_id: SpaceId(7),
                tree: &tree,
                memory: &memory,
                focus_owner: FocusOwner::Tiling(WindowId(2)),
                profile: &profile(),
                screen_bounds: bounds,
                presentation,
                windows_front_to_back: &[],
            },
        )
        .unwrap();

        assert!(state.is_valid(SpaceId(7), &tree, &profile()));
        assert!(!state.is_valid(SpaceId(8), &tree, &profile()));
        assert!(!state.is_valid(
            SpaceId(7),
            &tree,
            &SlotProfile::from_ratios(vec![0.3]).unwrap()
        ));

        let changed = ContainerNode::split(
            NodeId(10),
            SplitOrientation::Horizontal,
            vec![
                ContainerNode::leaf(NodeId(1), WindowId(2)),
                ContainerNode::leaf(NodeId(2), WindowId(1)),
                ContainerNode::leaf(NodeId(3), WindowId(3)),
            ],
            Some(vec![1.0, 1.0, 1.0]),
        );
        let mut changed_tree = ContainerTree::new(tree.config.clone());
        changed_tree.set_root(Some(changed));
        assert!(!state.is_valid(SpaceId(7), &changed_tree, &profile()));
    }
}
