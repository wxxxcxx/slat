use super::state::EngineState;
use crate::{
    ContainerId, ContainerNode, ContainerSpaceMoveOutcome, KnownSpaceSwitchOutcome, NodeId, Rect,
    Size, SpaceId, WindowId,
};

impl EngineState {
    /// Windows managed by any Known Space, in either layer.
    pub fn managed_window_ids(&self) -> Vec<WindowId> {
        self.spaces.managed_window_ids()
    }

    /// Tiling windows managed by any Known Space.
    pub fn tiling_window_ids(&self) -> Vec<WindowId> {
        self.spaces.tiling_window_ids()
    }

    pub fn parked_window_ids(&self) -> Vec<WindowId> {
        self.spaces.parked_window_ids()
    }

    /// Every window this engine parked, with its known offscreen frame and the
    /// Known Space that recorded the park. The hot-plug rescue judges these
    /// frames against the *current* display set (Spec §5.2).
    pub fn parked_frames(&self) -> Vec<(WindowId, Rect, SpaceId)> {
        self.spaces.parked_frames()
    }

    /// Rewrite a parked window's remembered offscreen frame after a display
    /// topology change. Returns whether a Space recorded the park. This never
    /// changes Space membership and never touches a window the engine did not
    /// park.
    pub fn reanchor_parked_window(&mut self, window_id: WindowId, frame: Rect) -> bool {
        self.spaces.reanchor_parked_window(window_id, frame)
    }

    /// The configured offscreen corner every park frame is anchored to.
    pub fn offscreen_corner(&self) -> crate::OffscreenCorner {
        self.spaces.config().offscreen_corner
    }

    pub fn parks_real_window(&self, window_id: WindowId) -> bool {
        self.spaces.parks_real_window(window_id)
    }

    pub fn window_ids_for_space(&self, space: SpaceId) -> Vec<WindowId> {
        self.spaces.window_ids_for_space(space)
    }

    pub fn contains_window_in_space(&self, space: SpaceId, window_id: WindowId) -> bool {
        self.spaces.contains_window_in_space(space, window_id)
    }

    pub fn is_floating_container(&self, window_id: WindowId) -> bool {
        self.spaces.is_floating_container(window_id)
    }

    pub fn insert_floating_into_initialized_space(
        &mut self,
        space: SpaceId,
        window_id: WindowId,
    ) -> bool {
        self.spaces.insert_floating_into_space(space, window_id)
    }

    pub fn switch_space(&mut self, space: SpaceId) -> KnownSpaceSwitchOutcome {
        self.spaces.switch_space(space)
    }

    pub fn ensure_space(&mut self, space: SpaceId) {
        self.spaces.ensure_space(space);
    }

    /// World-import seam: clears the current Known Space without touching the
    /// Space roster, so a fixture can exercise a pass against a named Owned
    /// Space while no Space is current.
    ///
    /// No runtime path may call this. Only `#[cfg(test)]` fixtures use it;
    /// production selects the current Space through [`Self::switch_space`]
    /// behind confirmed Space facts. `scripts/check-workspace` fails on any
    /// other caller.
    pub fn clear_current_space(&mut self) {
        self.spaces.clear_current_space();
    }

    /// Drops a window from every Known Space except `keep`; see
    /// [`crate::KnownSpaces::forget_window_in_other_spaces`]. Reports whether another
    /// Known Space still held the window.
    pub fn forget_from_other_spaces(&mut self, window_id: WindowId, keep: SpaceId) -> bool {
        self.spaces.forget_window_in_other_spaces(window_id, keep)
    }

    pub fn forget_windows_from_other_spaces(
        &mut self,
        window_ids: &[WindowId],
        keep: SpaceId,
    ) -> bool {
        self.spaces.forget_windows_in_other_spaces(window_ids, keep)
    }

    pub fn initialized_spaces(&self) -> Vec<SpaceId> {
        self.spaces.known_spaces()
    }

    pub fn remove_from_space(&mut self, space: SpaceId, window_id: WindowId) {
        self.spaces.remove_from_space(space, window_id);
    }

    pub fn remove_windows_from_space(&mut self, space: SpaceId, window_ids: &[WindowId]) {
        self.spaces.remove_windows_from_space(space, window_ids);
    }

    pub fn insert_into_initialized_space(
        &mut self,
        space: SpaceId,
        window_id: WindowId,
        screen_bounds: Rect,
    ) -> bool {
        self.spaces
            .insert_into_space(space, window_id, screen_bounds)
    }

    /// Moves a chain member to a 1-based slot; see
    /// [`crate::KnownSpaces::insert_window_at_slot`].
    pub fn insert_window_at_slot(
        &mut self,
        space: SpaceId,
        window_id: WindowId,
        slot: std::num::NonZeroUsize,
    ) -> Option<usize> {
        self.spaces.insert_window_at_slot(space, window_id, slot)
    }

    /// The container holding `window_id`, used by rule moves.
    pub fn window_container_id(&self, window_id: WindowId) -> Option<(SpaceId, ContainerId)> {
        self.spaces.window_container_id(window_id)
    }

    pub fn container_window_ids(
        &self,
        space: SpaceId,
        container_id: ContainerId,
    ) -> Option<Vec<WindowId>> {
        self.spaces.container_window_ids(space, container_id)
    }

    pub fn window_space(&self, window_id: WindowId) -> Option<SpaceId> {
        self.spaces.window_space(window_id)
    }

    pub fn move_container_to_space(
        &mut self,
        source_space: SpaceId,
        target_space: SpaceId,
        container_id: ContainerId,
        target_bounds: Rect,
        follow: bool,
    ) -> ContainerSpaceMoveOutcome {
        self.spaces.move_container_to_space(
            source_space,
            target_space,
            container_id,
            target_bounds,
            follow,
        )
    }

    /// World-import seam: imports a fixture or probe tree's leaf order and
    /// ratios into the current Known Space's Window Chain and Slot Profile.
    ///
    /// The imported tree is discarded. No runtime path may call this only
    /// `#[cfg(test)]` fixtures and the `spool_system_probe` binaries use it.
    /// `scripts/check-workspace` fails on any other caller.
    pub fn set_tree_root(&mut self, root: Option<ContainerNode>) {
        self.spaces.set_tree_root(root);
    }

    pub fn set_focused_node(&mut self, node_id: Option<NodeId>) {
        self.spaces.set_focused_node(node_id);
    }

    pub fn set_focused_window(&mut self, window_id: Option<WindowId>) {
        self.spaces.set_focused_window(window_id);
    }

    pub fn adjust_ratio(
        &mut self,
        split_id: NodeId,
        child_index: usize,
        delta: f64,
        min_size: Size,
        parent_rect: Rect,
    ) -> bool {
        self.spaces
            .adjust_ratio(split_id, child_index, delta, min_size, parent_rect)
    }

    pub fn swap_windows(&mut self, first: WindowId, second: WindowId) -> bool {
        self.spaces.swap_windows(first, second)
    }
}
