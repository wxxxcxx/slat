use super::types::{MaximizeExit, MaximizeLayer, MaximizeState};
use crate::{
    ContainerId, ContainerTree, FloatingLayer, FocusOwner, LayoutConfig, LayoutMemory,
    LogicalWindowId, Rect, SlotProfile, WindowChain, WindowChainEntry, spine_tree,
};
use std::collections::{BTreeMap, BTreeSet};

/// One Known Space's complete engine state.
///
/// The Window Chain and Slot Profile are the tiling truth. `FloatingLayer`,
/// `user_floating`, and `LayoutMemory` are the other durable per-Space facts.
/// A Spine Tree is never stored here, and the Focus Owner is never stored at
/// all: it is resolved on demand from the last `FocusChanged` event.
#[derive(Debug, Clone, PartialEq)]
pub struct KnownSpaceState {
    pub(in crate::known_spaces) window_chain: WindowChain,
    pub(in crate::known_spaces) slot_profile: SlotProfile,
    pub(in crate::known_spaces) departure_slots: BTreeMap<LogicalWindowId, usize>,
    pub(in crate::known_spaces) floating_layer: FloatingLayer,
    pub(in crate::known_spaces) user_floating: BTreeSet<LogicalWindowId>,
    pub(in crate::known_spaces) layout_memory: LayoutMemory,
    pub(in crate::known_spaces) maximize: Option<MaximizeState>,
    /// Monocle, the Space-level display mode a Maximize press toggles
    /// (ADR-0023 2026-12-06 Amendment). Session-only fact: never persisted,
    /// dropped with the Known Space itself.
    pub(in crate::known_spaces) monocle: bool,
}

impl KnownSpaceState {
    pub(in crate::known_spaces) fn new(slot_profile: SlotProfile) -> Self {
        Self {
            window_chain: WindowChain::default(),
            slot_profile,
            departure_slots: BTreeMap::new(),
            floating_layer: FloatingLayer::new(),
            user_floating: BTreeSet::new(),
            layout_memory: LayoutMemory::default(),
            maximize: None,
            monocle: false,
        }
    }

    /// Resolves one focus event against this Space.
    ///
    /// A window in the Window Chain is a Tiling Focus Owner, a window on the
    /// Floating Layer is a Floating one, and anything else (an unmanaged
    /// window, a window of another Space, or no event yet) falls back to the
    /// Space's own entry point so continuous consumers always have a container
    /// to draw. Commands never reach this: they resolve their source with a
    /// live read and fail closed instead.
    pub(in crate::known_spaces) fn focus_owner_for(
        &self,
        focus_event: Option<LogicalWindowId>,
    ) -> FocusOwner {
        match focus_event {
            Some(window_id) if self.window_chain.contains(window_id) => {
                FocusOwner::Tiling(window_id)
            }
            Some(window_id) if self.floating_layer.contains(window_id) => {
                FocusOwner::Floating(window_id)
            }
            _ => self.entry_focus_owner(),
        }
    }

    /// The Focus Owner this Space owns *because the event named one of its
    /// windows*, and no fallback.
    ///
    /// Insertion position and per-Space reporting use this: a Space the focus
    /// event does not name has no Focus Owner, which is different from the
    /// entry-point fallback continuous consumers draw with.
    pub(in crate::known_spaces) fn focus_in_space(
        &self,
        focus_event: Option<LogicalWindowId>,
    ) -> FocusOwner {
        match focus_event {
            Some(window_id) if self.window_chain.contains(window_id) => {
                FocusOwner::Tiling(window_id)
            }
            Some(window_id) if self.floating_layer.contains(window_id) => {
                FocusOwner::Floating(window_id)
            }
            _ => FocusOwner::None,
        }
    }

    /// The Focus Owner a Space falls back to when the focus event names no
    /// window of this Space: the first chain window, else the Floating Layer
    /// entry point.
    pub(in crate::known_spaces) fn entry_focus_owner(&self) -> FocusOwner {
        self.window_chain
            .window_ids()
            .first()
            .copied()
            .map(FocusOwner::Tiling)
            .or_else(|| self.floating_layer.entry_point().map(FocusOwner::Floating))
            .unwrap_or(FocusOwner::None)
    }

    pub(in crate::known_spaces) fn ensure_profile_for_chain(&mut self) {
        let slots = self.window_chain.len().saturating_sub(1);
        self.slot_profile.ensure_len(slots);
    }

    pub(in crate::known_spaces) fn insert_tiling_window(
        &mut self,
        window_id: LogicalWindowId,
        first_seen_seq: u64,
        focus: FocusOwner,
    ) {
        let _ = self.insert_tiling_window_with_restore(window_id, first_seen_seq, focus);
    }

    pub(in crate::known_spaces) fn insert_tiling_window_with_restore(
        &mut self,
        window_id: LogicalWindowId,
        first_seen_seq: u64,
        focus: FocusOwner,
    ) -> Option<usize> {
        let entry = WindowChainEntry {
            window_id,
            first_seen_seq,
        };
        let restored_slot = if let Some(slot) = self.departure_slots.remove(&window_id) {
            Some(self.window_chain.insert_at(entry, slot))
        } else {
            self.window_chain
                .insert_after_focus(entry, focus.tiling_window_id());
            None
        };
        self.ensure_profile_for_chain();
        restored_slot
    }

    pub(in crate::known_spaces) fn remove_tiling_window(&mut self, window_id: LogicalWindowId) {
        let departure_slot = self.window_chain.position(window_id);
        self.remove_tiling_window_at(window_id, departure_slot);
    }

    pub(in crate::known_spaces) fn remove_tiling_window_at(
        &mut self,
        window_id: LogicalWindowId,
        departure_slot: Option<usize>,
    ) {
        let Some(index) = self.window_chain.remove(window_id) else {
            return;
        };
        self.departure_slots
            .insert(window_id, departure_slot.unwrap_or(index));
        self.layout_memory.forget(window_id);
    }

    /// Drops a window from all per-Space facts without recording a departure
    /// slot. Used when an unpublished temporary logical window is folded back
    /// into its original window: it never owned a slot worth restoring.
    pub(in crate::known_spaces) fn discard_window(&mut self, window_id: LogicalWindowId) {
        if self.window_chain.remove(window_id).is_some() {
            self.slot_profile
                .truncate_len(self.window_chain.len().saturating_sub(1));
        }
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
    }

    /// Drops a window from all per-Space facts. Slot Profile ratios stay put.
    pub(in crate::known_spaces) fn forget_window(&mut self, window_id: LogicalWindowId) {
        let departure_slot = self.window_chain.position(window_id);
        self.forget_window_at(window_id, departure_slot);
    }

    pub(in crate::known_spaces) fn forget_windows(&mut self, window_ids: &[LogicalWindowId]) {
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
        window_id: LogicalWindowId,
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
    }

    pub(in crate::known_spaces) fn window_ids(&self) -> Vec<LogicalWindowId> {
        let mut ids = self.window_chain.window_ids();
        ids.extend(self.floating_layer.order().iter().copied());
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    pub(in crate::known_spaces) fn contains_window(&self, window_id: LogicalWindowId) -> bool {
        self.window_chain.contains(window_id) || self.floating_layer.contains(window_id)
    }

    pub(in crate::known_spaces) fn start_maximize(
        &mut self,
        target: LogicalWindowId,
        target_return_frame: Rect,
        parked_return_frames: BTreeMap<LogicalWindowId, Rect>,
    ) -> Option<MaximizeState> {
        if self.maximize.is_some() {
            return None;
        }
        // A target outside both durable layers is a standard window no Space
        // manages (yet): Monocle may still maximize it, and its layer is the
        // Floating one because it never joins the Window Chain.
        let layer = if self.window_chain.contains(target) {
            MaximizeLayer::Tiling
        } else {
            MaximizeLayer::Floating
        };
        let state = self.maximize_state(target, target_return_frame, layer, parked_return_frames);
        self.maximize = Some(state.clone());
        Some(state)
    }

    /// The one builder for a transient Maximize record: entry and the Monocle
    /// handoff differ only in the target, its return frame, the layer and the
    /// parked set they hand in.
    fn maximize_state(
        &self,
        target: LogicalWindowId,
        target_return_frame: Rect,
        layer: MaximizeLayer,
        parked_return_frames: BTreeMap<LogicalWindowId, Rect>,
    ) -> MaximizeState {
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
        MaximizeState {
            target,
            target_return_frame,
            layer,
            target_was_parked,
            target_was_proxy,
            target_return_state,
            parked_return_frames,
            parked_return_states,
        }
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

    /// Retarget an active Maximize from one window to another without leaving
    /// the mode (Monocle's direct handoff, ADR-0023 Amendment §3).
    ///
    /// The parked set is edited, never rebuilt: the outgoing target joins it
    /// with the container frame it returns to, and the incoming target leaves
    /// it. Every other parked neighbour keeps its recorded frame, which is what
    /// keeps the handoff to two visible writes. The incoming target's layer
    /// follows its durable membership, so a Floating Layer target keeps its
    /// Floating Layer return on exit and a Window Chain target keeps Tiling.
    pub(in crate::known_spaces) fn retarget_maximize(
        &mut self,
        target: LogicalWindowId,
        target_return_frame: Rect,
        departed_return_frame: Option<(LogicalWindowId, Rect)>,
    ) -> Option<MaximizeState> {
        let previous = self.maximize.as_ref()?;
        if previous.target == target {
            return None;
        }
        let mut parked_return_frames = previous.parked_return_frames.clone();
        parked_return_frames.remove(&target);
        if let Some((departed, frame)) = departed_return_frame {
            parked_return_frames.insert(departed, frame);
        }
        let layer = if self.window_chain.contains(target) {
            MaximizeLayer::Tiling
        } else {
            MaximizeLayer::Floating
        };
        let state = self.maximize_state(target, target_return_frame, layer, parked_return_frames);
        self.maximize = Some(state.clone());
        Some(state)
    }

    pub(in crate::known_spaces) fn is_monocle(&self) -> bool {
        self.monocle
    }

    pub(in crate::known_spaces) fn set_monocle(&mut self, enabled: bool) {
        self.monocle = enabled;
    }

    pub(in crate::known_spaces) fn spine_tree(&self, config: &LayoutConfig) -> ContainerTree {
        spine_tree(&self.window_chain, &self.slot_profile, config.clone())
    }

    /// The Spine Tree one pass over this Space sees: the same chain projection,
    /// with the pass's Focus Owner carried as the Focused Container input.
    ///
    /// The tree is rebuilt per call and never stored, so the focus input lives
    /// exactly as long as one pass instead of becoming a second focus record.
    pub(in crate::known_spaces) fn spine_tree_with_focus(
        &self,
        config: &LayoutConfig,
        focus: FocusOwner,
    ) -> ContainerTree {
        let mut tree = self.spine_tree(config);
        let focused = focus
            .tiling_window_id()
            .and_then(|window_id| tree.find_leaf(window_id))
            .map(|(node_id, _)| node_id);
        if focused.is_some() {
            tree.set_focused_node(focused);
        }
        tree
    }

    pub(in crate::known_spaces) fn container_window_ids(
        &self,
        container_id: ContainerId,
        config: &LayoutConfig,
    ) -> Option<Vec<LogicalWindowId>> {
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
