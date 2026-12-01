use super::types::{MaximizeExit, MaximizeLayer, MaximizeState};
use crate::{
    ContainerId, ContainerTree, FloatingLayer, FocusOwner, LayoutConfig, LayoutMemory, NodeId,
    Rect, SlotProfile, WindowChain, WindowChainEntry, WindowId, spine_tree,
};
use std::collections::{BTreeMap, BTreeSet};

/// One Known Space's complete engine state.
///
/// The Window Chain and Slot Profile are the tiling truth. `FloatingLayer`,
/// `FocusOwner`, `user_floating`, and `LayoutMemory` are the other durable
/// per-Space facts. A Spine Tree is never stored here.
#[derive(Debug, Clone, PartialEq)]
pub struct KnownSpaceState {
    pub(in crate::known_spaces) window_chain: WindowChain,
    pub(in crate::known_spaces) slot_profile: SlotProfile,
    pub(in crate::known_spaces) departure_slots: BTreeMap<WindowId, usize>,
    pub(in crate::known_spaces) floating_layer: FloatingLayer,
    pub(in crate::known_spaces) focus_owner: FocusOwner,
    pub(in crate::known_spaces) user_floating: BTreeSet<WindowId>,
    pub(in crate::known_spaces) layout_memory: LayoutMemory,
    pub(in crate::known_spaces) maximize: Option<MaximizeState>,
}

impl KnownSpaceState {
    pub(in crate::known_spaces) fn new(slot_profile: SlotProfile) -> Self {
        Self {
            window_chain: WindowChain::default(),
            slot_profile,
            departure_slots: BTreeMap::new(),
            floating_layer: FloatingLayer::new(),
            focus_owner: FocusOwner::None,
            user_floating: BTreeSet::new(),
            layout_memory: LayoutMemory::default(),
            maximize: None,
        }
    }

    pub(in crate::known_spaces) fn is_focus_owner_valid(&self) -> bool {
        match self.focus_owner {
            FocusOwner::Tiling(window_id) => self.window_chain.contains(window_id),
            FocusOwner::Floating(window_id) => self.floating_layer.contains(window_id),
            FocusOwner::None => false,
        }
    }

    pub(in crate::known_spaces) fn resolved_focus_owner(&self) -> FocusOwner {
        if self.is_focus_owner_valid() {
            return self.focus_owner;
        }
        self.window_chain
            .window_ids()
            .first()
            .copied()
            .map(FocusOwner::Tiling)
            .or_else(|| self.floating_layer.entry_point().map(FocusOwner::Floating))
            .unwrap_or(FocusOwner::None)
    }

    pub(in crate::known_spaces) fn restore_focus_owner(&mut self) {
        self.focus_owner = self.resolved_focus_owner();
    }

    pub(in crate::known_spaces) fn focus_tiling_window(&mut self, window_id: WindowId) {
        if self.window_chain.contains(window_id) {
            self.focus_owner = FocusOwner::Tiling(window_id);
        }
    }

    pub(in crate::known_spaces) fn focus_first_tiling_or_clear(&mut self) {
        self.focus_owner = self
            .window_chain
            .window_ids()
            .first()
            .copied()
            .map(FocusOwner::Tiling)
            .unwrap_or(FocusOwner::None);
    }

    pub(in crate::known_spaces) fn focus_first_tiling(&mut self) {
        if let Some(window_id) = self.window_chain.window_ids().first().copied() {
            self.focus_owner = FocusOwner::Tiling(window_id);
        }
    }

    pub(in crate::known_spaces) fn focus_last_tiling(&mut self) {
        if let Some(window_id) = self.window_chain.window_ids().last().copied() {
            self.focus_owner = FocusOwner::Tiling(window_id);
        }
    }

    pub(in crate::known_spaces) fn recover_floating_focus(&mut self) {
        self.focus_owner = self
            .floating_layer
            .entry_point()
            .map(FocusOwner::Floating)
            .or_else(|| {
                self.window_chain
                    .window_ids()
                    .first()
                    .copied()
                    .map(FocusOwner::Tiling)
            })
            .unwrap_or(FocusOwner::None);
    }

    pub(in crate::known_spaces) fn ensure_profile_for_chain(&mut self) {
        let slots = self.window_chain.len().saturating_sub(1);
        self.slot_profile.ensure_len(slots);
    }

    pub(in crate::known_spaces) fn insert_tiling_window(
        &mut self,
        window_id: WindowId,
        first_seen_seq: u64,
    ) {
        let _ = self.insert_tiling_window_with_restore(window_id, first_seen_seq);
    }

    pub(in crate::known_spaces) fn insert_tiling_window_with_restore(
        &mut self,
        window_id: WindowId,
        first_seen_seq: u64,
    ) -> Option<usize> {
        let focus_before_insert = self.focus_owner;
        let entry = WindowChainEntry {
            window_id,
            first_seen_seq,
        };
        let restored_slot = if let Some(slot) = self.departure_slots.remove(&window_id) {
            Some(self.window_chain.insert_at(entry, slot))
        } else {
            let focused = self.focus_owner.tiling_window_id();
            self.window_chain.insert_after_focus(entry, focused);
            None
        };
        self.ensure_profile_for_chain();
        let maximizes_this_window = self
            .maximize
            .as_ref()
            .is_some_and(|maximize| maximize.target == window_id);
        if self.maximize.is_some() && !maximizes_this_window {
            self.focus_owner = focus_before_insert;
            self.restore_focus_owner();
        } else {
            self.focus_owner = FocusOwner::Tiling(window_id);
        }
        restored_slot
    }

    pub(in crate::known_spaces) fn remove_tiling_window(&mut self, window_id: WindowId) {
        let departure_slot = self.window_chain.position(window_id);
        self.remove_tiling_window_at(window_id, departure_slot);
    }

    pub(in crate::known_spaces) fn remove_tiling_window_at(
        &mut self,
        window_id: WindowId,
        departure_slot: Option<usize>,
    ) {
        let Some(index) = self.window_chain.remove(window_id) else {
            return;
        };
        self.departure_slots
            .insert(window_id, departure_slot.unwrap_or(index));
        self.layout_memory.forget(window_id);
        if self.focus_owner == FocusOwner::Tiling(window_id) {
            let replacement = self
                .window_chain
                .window_ids()
                .get(index)
                .copied()
                .or_else(|| {
                    index
                        .checked_sub(1)
                        .and_then(|previous| self.window_chain.window_ids().get(previous).copied())
                });
            self.focus_owner = replacement
                .map(FocusOwner::Tiling)
                .or_else(|| self.floating_layer.entry_point().map(FocusOwner::Floating))
                .unwrap_or(FocusOwner::None);
        }
    }

    /// Drops a window from all per-Space facts. Slot Profile ratios stay put.
    pub(in crate::known_spaces) fn forget_window(&mut self, window_id: WindowId) {
        let departure_slot = self.window_chain.position(window_id);
        self.forget_window_at(window_id, departure_slot);
    }

    pub(in crate::known_spaces) fn forget_windows(&mut self, window_ids: &[WindowId]) {
        let departure_slots = window_ids
            .iter()
            .filter_map(|window_id| {
                self.window_chain
                    .position(*window_id)
                    .map(|slot| (*window_id, slot))
            })
            .collect::<BTreeMap<_, _>>();
        for window_id in window_ids {
            self.forget_window_at(*window_id, departure_slots.get(window_id).copied());
        }
    }

    pub(in crate::known_spaces) fn forget_window_at(
        &mut self,
        window_id: WindowId,
        departure_slot: Option<usize>,
    ) {
        self.remove_tiling_window_at(window_id, departure_slot);
        self.floating_layer.remove(window_id);
        self.user_floating.remove(&window_id);
        self.layout_memory.forget(window_id);
        if let Some(maximize) = &mut self.maximize {
            if maximize.target == window_id {
                self.maximize = None;
            } else {
                maximize.parked_return_frames.remove(&window_id);
            }
        }
        if self.focus_owner == FocusOwner::Floating(window_id) || !self.is_focus_owner_valid() {
            self.restore_focus_owner();
        }
    }

    pub(in crate::known_spaces) fn window_ids(&self) -> Vec<WindowId> {
        let mut ids = self.window_chain.window_ids();
        ids.extend(self.floating_layer.order().iter().copied());
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    pub(in crate::known_spaces) fn contains_window(&self, window_id: WindowId) -> bool {
        self.window_chain.contains(window_id) || self.floating_layer.contains(window_id)
    }

    pub(in crate::known_spaces) fn start_maximize(
        &mut self,
        target: WindowId,
        target_return_frame: Rect,
        parked_return_frames: BTreeMap<WindowId, Rect>,
    ) -> Option<MaximizeState> {
        if self.maximize.is_some() || !self.contains_window(target) {
            return None;
        }
        let layer = if self.window_chain.contains(target) {
            MaximizeLayer::Tiling
        } else {
            MaximizeLayer::Floating
        };
        let target_was_parked = self.layout_memory.parks_real_window(target);
        let target_was_proxy = self.layout_memory.has_standin_proxy(target);
        // A normal floating target returns to the frame it had when Maximize
        // began. Only proxy presentation needs the remembered layout effect so
        // the stand-in can be recreated after exit.
        let target_return_state = target_was_proxy
            .then(|| self.layout_memory.state_for_window(target))
            .flatten();
        let parked_return_states = parked_return_frames
            .keys()
            .filter_map(|window_id| {
                self.layout_memory
                    .state_for_window(*window_id)
                    .map(|state| (*window_id, state))
            })
            .collect();
        let state = MaximizeState {
            target,
            target_return_frame,
            layer,
            target_was_parked,
            target_was_proxy,
            target_return_state,
            parked_return_frames,
            parked_return_states,
        };
        self.focus_owner = match layer {
            MaximizeLayer::Tiling => FocusOwner::Tiling(target),
            MaximizeLayer::Floating => FocusOwner::Floating(target),
        };
        self.maximize = Some(state.clone());
        Some(state)
    }

    pub(in crate::known_spaces) fn stop_maximize(&mut self) -> Option<MaximizeExit> {
        let state = self.maximize.take()?;
        Some(MaximizeExit {
            target: state.target,
            target_return_frame: state.target_return_frame,
            layer: state.layer,
            target_was_parked: state.target_was_parked,
            target_was_proxy: state.target_was_proxy,
            target_return_state: state.target_return_state,
            parked_return_frames: state.parked_return_frames,
            parked_return_states: state.parked_return_states,
        })
    }

    pub(in crate::known_spaces) fn spine_tree(&self, config: &LayoutConfig) -> ContainerTree {
        spine_tree(&self.window_chain, &self.slot_profile, config.clone())
    }

    pub(in crate::known_spaces) fn window_for_node(
        &self,
        node_id: NodeId,
        config: &LayoutConfig,
    ) -> Option<WindowId> {
        let tree = self.spine_tree(config);
        tree.find_node(node_id)?
            .all_leaves()
            .first()
            .map(|(_, window_id)| *window_id)
    }

    pub(in crate::known_spaces) fn container_window_ids(
        &self,
        container_id: ContainerId,
        config: &LayoutConfig,
    ) -> Option<Vec<WindowId>> {
        match container_id {
            ContainerId::Tiling(node_id) => {
                self.spine_tree(config).find_node(node_id).map(|node| {
                    node.all_leaves()
                        .into_iter()
                        .map(|(_, window_id)| window_id)
                        .collect()
                })
            }
            ContainerId::Floating(window_id) => self
                .floating_layer
                .contains(window_id)
                .then_some(vec![window_id]),
        }
    }
}
