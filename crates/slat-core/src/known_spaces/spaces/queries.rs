use super::super::state::KnownSpaceState;
use super::super::types::{MaximizeExit, MaximizeState};
use super::KnownSpaces;
use crate::{ContainerId, FocusOwner, LayoutRecord, LogicalWindowId, Rect, SpaceId};
use std::collections::{BTreeMap, BTreeSet};

impl<E: LayoutRecord, F> KnownSpaces<E, F> {
    pub fn hidden_window_ids(&self) -> Vec<LogicalWindowId> {
        let mut ids = BTreeSet::new();
        for state in self.spaces.values() {
            ids.extend(state.layout_memory.hidden_window_ids());
        }
        ids.into_iter().collect()
    }

    pub fn hides_real_window(&self, window_id: LogicalWindowId) -> bool {
        self.spaces
            .values()
            .any(|state| state.layout_memory.hides_real_window(window_id))
    }

    /// Every window this engine hides offscreen, with the frame it is hidden
    /// at and the Known Space that owns the layout memory entry. A window can
    /// be known by several Spaces mid-migration; the first Space in id order
    /// wins so the projection is deterministic.
    pub fn hidden_frames(&self) -> Vec<(LogicalWindowId, Rect, SpaceId)> {
        let mut seen = BTreeSet::new();
        let mut frames = Vec::new();
        for (space, state) in &self.spaces {
            for (window_id, frame) in state.layout_memory.hidden_frames() {
                if seen.insert(window_id) {
                    frames.push((window_id, frame, *space));
                }
            }
        }
        frames
    }

    /// Rewrites one hidden window's remembered offscreen frame. Returns whether
    /// a Space recorded the hide; a window this engine never hid is left alone.
    pub fn reanchor_hidden_window(&mut self, window_id: LogicalWindowId, frame: Rect) -> bool {
        self.spaces
            .values_mut()
            .any(|state| state.layout_memory.reanchor_hidden_window(window_id, frame))
    }

    pub fn focus_owner_for_space(
        &self,
        space: SpaceId,
        focus_event: Option<LogicalWindowId>,
    ) -> FocusOwner {
        self.spaces
            .get(&space)
            .map(|state| state.focus_owner_for(focus_event))
            .unwrap_or(FocusOwner::None)
    }

    /// The Focus Owner the focus event gives one Space, with the entry-point
    /// fallback a layout pass needs so it always has a Focused Container.
    pub fn focus_owner_in_space(
        &self,
        space: SpaceId,
        focus_event: Option<LogicalWindowId>,
    ) -> FocusOwner {
        self.focus_owner_for_space(space, focus_event)
    }

    /// The Focus Owner the focus event gives this Space, without the
    /// entry-point fallback. `None` means the event names no window of it.
    pub fn focus_in_space(
        &self,
        space: SpaceId,
        focus_event: Option<LogicalWindowId>,
    ) -> FocusOwner {
        self.spaces
            .get(&space)
            .map(|state| state.focus_in_space(focus_event))
            .unwrap_or(FocusOwner::None)
    }

    pub fn window_ids_for_space(&self, space: SpaceId) -> Vec<LogicalWindowId> {
        self.spaces
            .get(&space)
            .map(KnownSpaceState::window_ids)
            .unwrap_or_default()
    }

    pub fn contains_window_in_space(&self, space: SpaceId, window_id: LogicalWindowId) -> bool {
        self.spaces
            .get(&space)
            .is_some_and(|state| state.contains_window(window_id))
    }

    pub fn managed_window_ids(&self) -> Vec<LogicalWindowId> {
        let mut ids = BTreeSet::new();
        for state in self.spaces.values() {
            ids.extend(state.window_ids());
        }
        ids.into_iter().collect()
    }

    pub fn tiling_window_ids(&self) -> Vec<LogicalWindowId> {
        let mut ids = BTreeSet::new();
        for state in self.spaces.values() {
            ids.extend(state.window_chain.window_ids());
        }
        ids.into_iter().collect()
    }

    pub fn contains_window(&self, window_id: LogicalWindowId) -> bool {
        self.spaces
            .values()
            .any(|state| state.contains_window(window_id))
    }

    pub fn is_floating_container(&self, window_id: LogicalWindowId) -> bool {
        self.spaces
            .values()
            .any(|state| state.floating_layer.contains(window_id))
    }

    pub fn container_window_ids(
        &self,
        space: SpaceId,
        container_id: ContainerId,
    ) -> Option<Vec<LogicalWindowId>> {
        self.spaces
            .get(&space)?
            .container_window_ids(container_id, &self.config)
    }

    pub fn window_space(&self, window_id: LogicalWindowId) -> Option<SpaceId> {
        self.spaces
            .iter()
            .find_map(|(space, state)| state.contains_window(window_id).then_some(*space))
    }

    pub fn focus_owner(&self, focus_event: Option<LogicalWindowId>) -> FocusOwner {
        self.current_state()
            .map(|state| state.focus_owner_for(focus_event))
            .unwrap_or(FocusOwner::None)
    }

    pub fn focused_window_id(
        &self,
        focus_event: Option<LogicalWindowId>,
    ) -> Option<LogicalWindowId> {
        self.current_view()
            .and_then(|view| view.focused_window_id(focus_event))
    }

    pub fn maximize_for_space(&self, space: SpaceId) -> Option<&MaximizeState<E>> {
        self.spaces.get(&space)?.maximize.as_ref()
    }

    pub fn maximize_for_space_mut(&mut self, space: SpaceId) -> Option<&mut MaximizeState<E>> {
        self.spaces.get_mut(&space)?.maximize.as_mut()
    }

    pub fn maximize_target(&self) -> Option<LogicalWindowId> {
        self.current_view().and_then(|view| view.maximize_target())
    }

    pub fn is_maximizing(&self) -> bool {
        self.current_view().is_some_and(|view| view.is_maximizing())
    }

    pub fn start_maximize(
        &mut self,
        target: LogicalWindowId,
        target_return_frame: Rect,
        hidden_return_frames: BTreeMap<LogicalWindowId, Rect>,
    ) -> Option<MaximizeState<E>> {
        self.current_state_mut()?
            .start_maximize(target, target_return_frame, hidden_return_frames)
    }

    /// [`Self::start_maximize`] addressed to a named Known Space: Monocle's
    /// evaluation may run for a Space the user is looking at while the engine
    /// has not adopted it as current yet.
    pub fn start_maximize_in_space(
        &mut self,
        space: SpaceId,
        target: LogicalWindowId,
        target_return_frame: Rect,
        hidden_return_frames: BTreeMap<LogicalWindowId, Rect>,
    ) -> Option<MaximizeState<E>> {
        self.spaces.get_mut(&space)?.start_maximize(
            target,
            target_return_frame,
            hidden_return_frames,
        )
    }

    /// Ends Maximize in a named Known Space without switching the active
    /// Space. Lifecycle exits can target a display or Space that is no longer
    /// current when the event arrives.
    pub fn stop_maximize_in_space(&mut self, space: SpaceId) -> Option<MaximizeExit<E>> {
        self.spaces.get_mut(&space)?.stop_maximize()
    }

    /// Every Known Space currently holding transient Maximize state. A
    /// display topology change ends all of them before one new layout pass.
    pub fn maximizing_spaces(&self) -> Vec<SpaceId> {
        self.spaces
            .iter()
            .filter_map(|(space, state)| state.maximize.is_some().then_some(*space))
            .collect()
    }
}
