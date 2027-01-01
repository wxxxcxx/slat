use super::super::types::{
    ActiveSpaceOutcome, ContainerSpaceMoveOutcome, ContainerSpaceMoveRejection,
};
use super::KnownSpaces;
use crate::{ContainerId, FocusOwner, LayoutRecord, LogicalWindowId, Rect, SpaceId};
use std::collections::BTreeSet;

impl<E: LayoutRecord, F: Clone> KnownSpaces<E, F> {
    pub fn remove_window(&mut self, window_id: LogicalWindowId) -> ActiveSpaceOutcome {
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.forget_window(window_id);
        ActiveSpaceOutcome::Applied
    }

    pub fn forget_windows_in_other_spaces(
        &mut self,
        window_ids: &[LogicalWindowId],
        keep: SpaceId,
    ) -> bool {
        let mut user_floating = BTreeSet::new();
        let mut evicted = false;
        for (space, state) in &mut self.spaces {
            if *space == keep {
                continue;
            }
            evicted |= window_ids
                .iter()
                .any(|window_id| state.contains_window(*window_id));
            user_floating.extend(
                window_ids
                    .iter()
                    .filter(|window_id| state.user_floating.contains(window_id))
                    .copied(),
            );
            state.forget_windows(window_ids);
        }
        if let Some(state) = self.spaces.get_mut(&keep) {
            state.user_floating.extend(user_floating);
        }
        evicted
    }

    /// Drops a window from every Known Space without recording a departure
    /// slot, so folding an unpublished temporary logical window back into its
    /// original never makes the temporary look like a closed tile.
    pub fn discard_window(&mut self, window_id: LogicalWindowId) -> bool {
        let mut removed = false;
        for state in self.spaces.values_mut() {
            if state.contains_window(window_id) {
                removed = true;
            }
            state.discard_window(window_id);
        }
        removed
    }

    pub fn remove_from_space(&mut self, space: SpaceId, window_id: LogicalWindowId) -> bool {
        let Some(state) = self.spaces.get_mut(&space) else {
            return false;
        };
        state.forget_window(window_id);
        true
    }

    pub fn remove_windows_from_space(
        &mut self,
        space: SpaceId,
        window_ids: &[LogicalWindowId],
    ) -> bool {
        let Some(state) = self.spaces.get_mut(&space) else {
            return false;
        };
        state.forget_windows(window_ids);
        true
    }

    pub fn insert_into_space(
        &mut self,
        space: SpaceId,
        window_id: LogicalWindowId,
        _screen_bounds: Rect,
        focus: FocusOwner,
    ) -> bool {
        let is_current = self.current_space == Some(space);
        let seq = self.assign_first_seen(window_id);
        let Some(state) = self.spaces.get_mut(&space) else {
            return false;
        };
        if is_current && state.floating_layer.contains(window_id) {
            return true;
        }
        if !state.window_chain.contains(window_id) {
            state.insert_tiling_window(window_id, seq, focus);
            state.layout_memory.forget(window_id);
        }
        true
    }

    pub fn insert_floating_into_space(
        &mut self,
        space: SpaceId,
        window_id: LogicalWindowId,
    ) -> bool {
        let Some(state) = self.spaces.get_mut(&space) else {
            return false;
        };
        state.floating_layer.add(window_id);
        true
    }

    pub fn move_container_to_space(
        &mut self,
        source_space: SpaceId,
        target_space: SpaceId,
        container_id: ContainerId,
        _target_bounds: Rect,
        follow: bool,
        focus: FocusOwner,
    ) -> ContainerSpaceMoveOutcome {
        if source_space == target_space {
            return ContainerSpaceMoveOutcome::Rejected(ContainerSpaceMoveRejection::SameSpace);
        }
        let Some(source) = self.spaces.get(&source_space).cloned() else {
            return ContainerSpaceMoveOutcome::Rejected(
                ContainerSpaceMoveRejection::UnknownSourceSpace,
            );
        };
        if !self.spaces.contains_key(&target_space) {
            return ContainerSpaceMoveOutcome::Rejected(
                ContainerSpaceMoveRejection::UnknownTargetSpace,
            );
        }
        let Some(windows) = source.container_window_ids(container_id, &self.config) else {
            // Tiling ContainerIDs repeat across Spaces, so the source Space is
            // the only authority on whether *this* Space holds the container.
            // A match in some other Space means the caller named a container
            // from a different tree; anything else is simply not found.
            let rejection = if self.spaces.iter().any(|(space, state)| {
                *space != source_space
                    && state
                        .container_window_ids(container_id, &self.config)
                        .is_some()
            }) {
                ContainerSpaceMoveRejection::CrossTree
            } else {
                ContainerSpaceMoveRejection::NotFound
            };
            return ContainerSpaceMoveOutcome::Rejected(rejection);
        };
        if windows.is_empty() {
            return ContainerSpaceMoveOutcome::Rejected(
                ContainerSpaceMoveRejection::IncompatibleSubtree,
            );
        }

        let mut staged_source = source;
        // Invariant: a missing `target_space` entry was rejected as
        // `UnknownTargetSpace` above, so the entry exists here.
        #[allow(clippy::unwrap_used)]
        let mut staged_target = self.spaces.get(&target_space).cloned().unwrap();
        for window_id in &windows {
            staged_source.forget_window(*window_id);
        }
        match container_id {
            ContainerId::Tiling(_) => {
                for window_id in &windows {
                    let seq = self.assign_first_seen(*window_id);
                    staged_target.insert_tiling_window(*window_id, seq, focus);
                    staged_target.layout_memory.forget(*window_id);
                }
            }
            ContainerId::Floating(window_id) => {
                staged_target.floating_layer.add(window_id);
            }
        }
        self.spaces.insert(source_space, staged_source);
        self.spaces.insert(target_space, staged_target);
        if follow {
            self.switch_space(target_space);
        }
        ContainerSpaceMoveOutcome::Moved
    }

    /// Moves one window to a 1-based slot in `space`'s Window Chain.
    ///
    /// Slot 1 is the chain head and a slot past the chain end clamps to the
    /// tail (spec Q4). The window must already be a chain member; a floating
    /// or unknown window returns `None` so a rule never invents a slot for a
    /// window that has no chain identity. Returns the resulting 0-based index.
    pub fn insert_window_at_slot(
        &mut self,
        space: SpaceId,
        window_id: LogicalWindowId,
        slot: std::num::NonZeroUsize,
    ) -> Option<usize> {
        let state = self.spaces.get_mut(&space)?;
        let entry = *state
            .window_chain
            .entries()
            .iter()
            .find(|entry| entry.window_id == window_id)?;
        let index = state.window_chain.insert_at(entry, slot.get() - 1);
        state.ensure_profile_for_chain();
        Some(index)
    }

    /// The container that currently holds `window_id`, with its Space.
    ///
    /// Move paths need the engine's own container identity; deriving it here
    /// keeps every caller on the Window Chain / Floating Layer truth instead
    /// of guessing from a window id.
    pub fn window_container_id(
        &self,
        window_id: LogicalWindowId,
    ) -> Option<(SpaceId, ContainerId)> {
        let space = self.window_space(window_id)?;
        let state = self.spaces.get(&space)?;
        if state.floating_layer.contains(window_id) {
            return Some((space, ContainerId::floating(window_id)));
        }
        let (node_id, _) = state.spine_tree(&self.config).find_leaf(window_id)?;
        Some((space, ContainerId::tiling(node_id)))
    }
}
