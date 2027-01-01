use super::placement::{
    SlotDragHandleGeometry, SlotDragTarget, SlotDragWindowRect, source_slot_placement,
};
use crate::{
    ContainerTree, FocusOwner, LayoutMemory, LayoutRecord, LogicalWindowId, Point, Rect, Size,
    SlotProfile, SpaceId,
};

#[derive(Debug, Clone, PartialEq)]
pub struct SlotDragState {
    space_id: SpaceId,
    source: SlotDragTarget,
    /// The pointer position the gesture armed at: the lifted cover keeps the
    /// grab point under the pointer while it follows (spec §2.2).
    grab_point: Point,
    chain: Vec<LogicalWindowId>,
    profile: SlotProfile,
    targets: Vec<SlotDragTarget>,
    windows_front_to_back: Vec<SlotDragWindowRect>,
}

/// Pick the tiled window a gesture and its handle follow: the pointer-hovered
/// Slot when the daemon resolved one, the focus owner otherwise.
///
/// A hovered window that is no longer a tiled leaf (the pointer fact predates
/// the last layout pass) falls back to the focus owner instead of failing, so
/// a stale fact can never leave the user without a handle.
fn source_window_of(
    tree: &ContainerTree,
    hovered: Option<LogicalWindowId>,
    focus_owner: FocusOwner,
) -> Option<LogicalWindowId> {
    let focused = focus_owner.tiling_window_id();
    let is_tiled =
        |window_id: LogicalWindowId| tree.all_leaves().iter().any(|(_, id)| *id == window_id);
    match hovered {
        Some(hovered) if is_tiled(hovered) => Some(hovered),
        Some(_) => focused,
        None => focused,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SlotDragContext<'a, E: LayoutRecord = Rect, F = ()> {
    pub space_id: SpaceId,
    pub tree: &'a ContainerTree,
    pub memory: &'a LayoutMemory<E, F>,
    pub focus_owner: FocusOwner,
    /// The tiled Slot the pointer hovers right now, when the daemon knows it.
    /// The handle lives on the Slot the pointer points at, not on the focused
    /// one, so a gesture starts from the hovered Slot and falls back to the
    /// focus owner only when no hover target was resolved.
    pub hovered_source: Option<LogicalWindowId>,
    pub profile: &'a SlotProfile,
    pub screen_bounds: Rect,
    /// The handle's hit size, supplied by the caller from its presentation
    /// spec: core never reads presentation values.
    pub handle_hit_size: Size,
    pub windows_front_to_back: &'a [SlotDragWindowRect],
}

impl SlotDragState {
    pub fn begin<E: LayoutRecord, F>(
        point: Point,
        context: SlotDragContext<'_, E, F>,
    ) -> Option<Self> {
        let layouts = context.tree.compute_layout(context.screen_bounds);
        let source_window =
            source_window_of(context.tree, context.hovered_source, context.focus_owner)?;
        let source = source_slot_placement(
            context.tree,
            source_window,
            &layouts,
            context.screen_bounds,
            context.handle_hit_size,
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
                    interaction_rect: context.memory.visible_rect(*window_id).unwrap_or(slot_rect),
                })
            })
            .collect::<Vec<_>>();

        Some(Self {
            space_id: context.space_id,
            grab_point: point,
            source: SlotDragTarget {
                slot: source.source_slot,
                window_id: source.source_window,
                slot_rect: source.slot_rect,
                interaction_rect: context
                    .memory
                    .visible_rect(source.source_window)
                    .unwrap_or(source.slot_rect),
            },
            chain: context.tree.all_window_ids(),
            profile: context.profile.clone(),
            targets,
            windows_front_to_back: context.windows_front_to_back.to_vec(),
        })
    }

    /// The pure handle geometry of the focused tiled Slot.
    pub fn handle_geometry(
        tree: &ContainerTree,
        focus_owner: FocusOwner,
        screen_bounds: Rect,
        handle_hit_size: Size,
    ) -> Option<SlotDragHandleGeometry> {
        Self::handle_geometry_for(tree, None, focus_owner, screen_bounds, handle_hit_size)
    }

    /// Place the handle on the Slot under the pointer, falling back to the
    /// focused Slot.
    ///
    /// `hovered` is the tiled window the pointer currently hovers, as resolved
    /// by the daemon from the WindowServer hit-test order. It wins over
    /// `focus_owner` because the handle belongs to the window the user points
    /// at (ADR-0043 §5): hovering a non-focused tiled window must show that
    /// window's handle without moving focus first.
    pub fn handle_geometry_for(
        tree: &ContainerTree,
        hovered: Option<LogicalWindowId>,
        focus_owner: FocusOwner,
        screen_bounds: Rect,
        handle_hit_size: Size,
    ) -> Option<SlotDragHandleGeometry> {
        let layouts = tree.compute_layout(screen_bounds);
        let source_window = source_window_of(tree, hovered, focus_owner)?;
        source_slot_placement(
            tree,
            source_window,
            &layouts,
            screen_bounds,
            handle_hit_size,
        )
    }

    pub fn source_window(&self) -> LogicalWindowId {
        self.source.window_id
    }

    pub const fn space_id(&self) -> SpaceId {
        self.space_id
    }

    /// The pointer position the gesture armed at, in screen coordinates.
    pub const fn grab_point(&self) -> Point {
        self.grab_point
    }

    /// The source Slot's rect, frozen at MouseDown.
    pub const fn source_slot_rect(&self) -> Rect {
        self.source.slot_rect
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

    pub fn target_windows(&self) -> impl Iterator<Item = LogicalWindowId> + '_ {
        self.targets.iter().map(|target| target.window_id)
    }

    /// The target under `point` at event-time coordinates, or `None` when the
    /// pointer is over the source, empty space, or an occluded Slot.
    pub fn window_at(&self, point: Point) -> Option<LogicalWindowId> {
        self.target_at(point).map(|target| target.window_id)
    }

    pub fn tracks_window(&self, window_id: LogicalWindowId) -> bool {
        self.chain.contains(&window_id)
    }

    pub fn is_valid(&self, space_id: SpaceId, tree: &ContainerTree, profile: &SlotProfile) -> bool {
        self.space_id == space_id && self.chain == tree.all_window_ids() && &self.profile == profile
    }
}
