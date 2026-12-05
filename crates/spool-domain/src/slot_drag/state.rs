use super::placement::{
    SlotDragContext, SlotDragHandlePlacement, SlotDragTarget, SlotDragWindowRect,
    source_slot_placement,
};
use crate::{
    ContainerTree, FocusOwner, InteractionPresentationSpec, Point, Rect, SlotProfile, SpaceId,
    WindowId,
};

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
            context.screen_bounds,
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
        let source =
            source_slot_placement(tree, focus_owner, &layouts, screen_bounds, presentation)?;
        Some(SlotDragHandlePlacement {
            space_id,
            source_slot: source.source_slot,
            source_window: source.source_window,
            slot_rect: source.slot_rect,
            handle_rect: source.handle_rect,
            // The raw geometry placement carries no occlusion knowledge; the
            // daemon computes the difference and the reveal verdict before
            // delivering it (ADR-0043 §2/§5).
            visible_rects: Vec::new(),
            revealed: false,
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

    /// Candidate targets, including the one under the pointer. The backdrop
    /// surfaces use the window identity; the slot index only matters for the
    /// swap itself.
    pub fn targets(&self) -> impl Iterator<Item = &SlotDragTarget> + '_ {
        self.targets.iter()
    }

    pub fn target_windows(&self) -> impl Iterator<Item = WindowId> + '_ {
        self.targets.iter().map(|target| target.window_id)
    }

    /// The target under `point` at event-time coordinates, or `None` when the
    /// pointer is over the source, empty space, or an occluded Slot.
    pub fn window_at(&self, point: Point) -> Option<WindowId> {
        self.target_at(point).map(|target| target.window_id)
    }

    pub fn tracks_window(&self, window_id: WindowId) -> bool {
        self.chain.contains(&window_id)
    }

    pub fn is_valid(&self, space_id: SpaceId, tree: &ContainerTree, profile: &SlotProfile) -> bool {
        self.space_id == space_id && self.chain == tree.all_window_ids() && &self.profile == profile
    }
}
