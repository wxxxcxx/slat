//! The current Known Space and every Known Space's complete engine state.

use crate::{
    ContainerId, ContainerNode, ContainerSwapOutcome, ContainerSwapRejection, ContainerTree,
    DiagnosticsReporting, FloatingLayer, FocusCommand, FocusDirection, FocusOwner, FocusWrapping,
    LayoutConfig, LayoutMemory, LayoutPassReport, LiveWindow, NodeId, RATIO_SHARE_MAX,
    RATIO_SHARE_MIN, Rect, Size, SlotProfile, SpaceId, SplitOrientation, StandInPresenter,
    WindowChain, WindowChainEntry, WindowClass, WindowFacts, WindowId, WindowLimits, WindowReading,
    WindowWriting, spine_leaf_id, spine_slot_for_split_id, spine_split_orientation, spine_tree,
};
use std::collections::{BTreeMap, BTreeSet};

/// Result of [`KnownSpaces::ensure_space`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceCreationOutcome {
    Created,
    AlreadyKnown,
}

/// Result of [`KnownSpaces::switch_space`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnownSpaceSwitchOutcome {
    Switched,
    AlreadyCurrent,
    UnknownSpace,
}

/// Result of a write that can only run against the current Known Space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveSpaceOutcome {
    Applied,
    NoActiveSpace,
}

/// Result of editing the current Known Space's Slot Profile through a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotProfileEditOutcome {
    Applied,
    Busy,
    NoActiveSpace,
    InvalidSlot,
    InvalidRatio,
    NoResetSnapshot,
    /// The focused window is not tiled, so there is no split to adjust.
    NoFocusedTilingWindow,
    /// The tiled focus has no adjacent split (the chain holds one window).
    NoRatioNeighbour,
}

impl SlotProfileEditOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Busy => "busy",
            Self::NoActiveSpace => "noActiveSpace",
            Self::InvalidSlot => "invalidSlot",
            Self::InvalidRatio => "invalidRatio",
            Self::NoResetSnapshot => "noResetSnapshot",
            Self::NoFocusedTilingWindow => "noFocusedTilingWindow",
            Self::NoRatioNeighbour => "noRatioNeighbour",
        }
    }
}

/// One focused-window ratio shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutRatioAction {
    /// Move to the next configured preset share, wrapping at the end.
    Cycle,
    /// Grow the focused share by the configured step, clamped to the bounds.
    Grow,
    /// Shrink the focused share by the configured step, clamped to the bounds.
    Shrink,
}

impl LayoutRatioAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cycle => "cycle",
            Self::Grow => "grow",
            Self::Shrink => "shrink",
        }
    }
}

/// Observable result of reconciling one live window into a Known Space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveWindowReconcileOutcome {
    pub window_id: WindowId,
    pub class: Option<WindowClass>,
    pub restored_slot: Option<usize>,
}

/// Which durable layer a maximized window belongs to. Maximize never moves a
/// window between the Window Chain and Floating Layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaximizeLayer {
    Tiling,
    Floating,
}

/// Transient maximize facts for one Known Space. The target and return frame
/// live here; all durable layout truth stays in the Window Chain, Slot Profile,
/// Floating Layer and `user_floating`.
#[derive(Debug, Clone, PartialEq)]
pub struct MaximizeState {
    pub target: WindowId,
    pub target_return_frame: Rect,
    pub layer: MaximizeLayer,
    pub target_was_parked: bool,
    pub target_was_proxy: bool,
    pub target_return_state: Option<crate::WindowTileState>,
    pub parked_return_frames: BTreeMap<WindowId, Rect>,
    pub parked_return_states: BTreeMap<WindowId, crate::WindowTileState>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MaximizeExit {
    pub target: WindowId,
    pub target_return_frame: Rect,
    pub layer: MaximizeLayer,
    pub target_was_parked: bool,
    pub target_was_proxy: bool,
    pub target_return_state: Option<crate::WindowTileState>,
    pub parked_return_frames: BTreeMap<WindowId, Rect>,
    pub parked_return_states: BTreeMap<WindowId, crate::WindowTileState>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerSpaceMoveOutcome {
    Moved,
    Rejected(ContainerSpaceMoveRejection),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerSpaceMoveRejection {
    SameSpace,
    UnknownSourceSpace,
    UnknownTargetSpace,
    NotFound,
    CrossTree,
    IncompatibleSubtree,
}

/// A user-visible edge of the Window Chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainEdge {
    First,
    Last,
}

/// Why an explicit or focused Window Chain insert was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowInsertError {
    Busy,
    NoActiveSpace,
    NoFocusedWindow,
    UnknownWindow,
    InvalidSlot,
}

impl WindowInsertError {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Busy => "busy",
            Self::NoActiveSpace => "noActiveSpace",
            Self::NoFocusedWindow => "noFocusedWindow",
            Self::UnknownWindow => "unknownWindow",
            Self::InvalidSlot => "invalidSlot",
        }
    }
}

/// One Known Space's complete engine state.
///
/// The Window Chain and Slot Profile are the tiling truth. `FloatingLayer`,
/// `FocusOwner`, `user_floating`, and `LayoutMemory` are the other durable
/// per-Space facts. A Spine Tree is never stored here.
#[derive(Debug, Clone, PartialEq)]
pub struct KnownSpaceState {
    window_chain: WindowChain,
    slot_profile: SlotProfile,
    departure_slots: BTreeMap<WindowId, usize>,
    floating_layer: FloatingLayer,
    focus_owner: FocusOwner,
    user_floating: BTreeSet<WindowId>,
    layout_memory: LayoutMemory,
    maximize: Option<MaximizeState>,
}

impl KnownSpaceState {
    fn new(slot_profile: SlotProfile) -> Self {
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

    fn is_focus_owner_valid(&self) -> bool {
        match self.focus_owner {
            FocusOwner::Tiling(window_id) => self.window_chain.contains(window_id),
            FocusOwner::Floating(window_id) => self.floating_layer.contains(window_id),
            FocusOwner::None => false,
        }
    }

    fn resolved_focus_owner(&self) -> FocusOwner {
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

    fn restore_focus_owner(&mut self) {
        self.focus_owner = self.resolved_focus_owner();
    }

    fn focus_tiling_window(&mut self, window_id: WindowId) {
        if self.window_chain.contains(window_id) {
            self.focus_owner = FocusOwner::Tiling(window_id);
        }
    }

    fn focus_first_tiling_or_clear(&mut self) {
        self.focus_owner = self
            .window_chain
            .window_ids()
            .first()
            .copied()
            .map(FocusOwner::Tiling)
            .unwrap_or(FocusOwner::None);
    }

    fn focus_first_tiling(&mut self) {
        if let Some(window_id) = self.window_chain.window_ids().first().copied() {
            self.focus_owner = FocusOwner::Tiling(window_id);
        }
    }

    fn focus_last_tiling(&mut self) {
        if let Some(window_id) = self.window_chain.window_ids().last().copied() {
            self.focus_owner = FocusOwner::Tiling(window_id);
        }
    }

    fn recover_floating_focus(&mut self) {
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

    fn ensure_profile_for_chain(&mut self) {
        let slots = self.window_chain.len().saturating_sub(1);
        self.slot_profile.ensure_len(slots);
    }

    fn insert_tiling_window(&mut self, window_id: WindowId, first_seen_seq: u64) {
        let _ = self.insert_tiling_window_with_restore(window_id, first_seen_seq);
    }

    fn insert_tiling_window_with_restore(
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

    fn remove_tiling_window(&mut self, window_id: WindowId) {
        let departure_slot = self.window_chain.position(window_id);
        self.remove_tiling_window_at(window_id, departure_slot);
    }

    fn remove_tiling_window_at(&mut self, window_id: WindowId, departure_slot: Option<usize>) {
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
    fn forget_window(&mut self, window_id: WindowId) {
        let departure_slot = self.window_chain.position(window_id);
        self.forget_window_at(window_id, departure_slot);
    }

    fn forget_windows(&mut self, window_ids: &[WindowId]) {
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

    fn forget_window_at(&mut self, window_id: WindowId, departure_slot: Option<usize>) {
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

    fn window_ids(&self) -> Vec<WindowId> {
        let mut ids = self.window_chain.window_ids();
        ids.extend(self.floating_layer.order().iter().copied());
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    fn contains_window(&self, window_id: WindowId) -> bool {
        self.window_chain.contains(window_id) || self.floating_layer.contains(window_id)
    }

    fn start_maximize(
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

    fn stop_maximize(&mut self) -> Option<MaximizeExit> {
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

    fn spine_tree(&self, config: &LayoutConfig) -> ContainerTree {
        spine_tree(&self.window_chain, &self.slot_profile, config.clone())
    }

    fn window_for_node(&self, node_id: NodeId, config: &LayoutConfig) -> Option<WindowId> {
        let tree = self.spine_tree(config);
        tree.find_node(node_id)?
            .all_leaves()
            .first()
            .map(|(_, window_id)| *window_id)
    }

    fn container_window_ids(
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

/// Read-only view of one Known Space. `tree()` is always a newly built Spine
/// Tree projection; callers cannot mutate it to change layout truth.
#[derive(Debug, Clone, Copy)]
pub struct KnownSpaceView<'a> {
    state: &'a KnownSpaceState,
    config: &'a LayoutConfig,
}

impl<'a> KnownSpaceView<'a> {
    pub fn spine_tree(&self) -> ContainerTree {
        self.state.spine_tree(self.config)
    }

    pub fn window_chain(&self) -> &'a WindowChain {
        &self.state.window_chain
    }

    pub fn slot_profile(&self) -> &'a SlotProfile {
        &self.state.slot_profile
    }

    pub fn floating_layer(&self) -> &'a FloatingLayer {
        &self.state.floating_layer
    }

    pub fn focus_owner(&self) -> FocusOwner {
        self.state.focus_owner
    }

    pub fn focused_window_id(&self) -> Option<WindowId> {
        match self.state.focus_owner {
            FocusOwner::Tiling(window_id) | FocusOwner::Floating(window_id) => Some(window_id),
            FocusOwner::None => None,
        }
    }

    pub fn layout_memory(&self) -> &'a LayoutMemory {
        &self.state.layout_memory
    }

    pub fn maximize(&self) -> Option<&'a MaximizeState> {
        self.state.maximize.as_ref()
    }

    pub fn maximize_target(&self) -> Option<WindowId> {
        self.state.maximize.as_ref().map(|state| state.target)
    }

    pub fn is_maximizing(&self) -> bool {
        self.state.maximize.is_some()
    }

    pub fn user_floating(&self) -> &'a BTreeSet<WindowId> {
        &self.state.user_floating
    }

    pub fn window_ids(&self) -> Vec<WindowId> {
        self.state.window_ids()
    }

    pub fn contains_window(&self, window_id: WindowId) -> bool {
        self.state.contains_window(window_id)
    }
}

/// The current Known Space and every known [`KnownSpaceState`].
#[derive(Debug, Clone, PartialEq)]
pub struct KnownSpaces {
    config: LayoutConfig,
    current_space: Option<SpaceId>,
    spaces: BTreeMap<SpaceId, KnownSpaceState>,
    pending_profiles: BTreeMap<SpaceId, SlotProfile>,
    reset_snapshots: BTreeMap<SpaceId, SlotProfile>,
    first_seen: BTreeMap<WindowId, u64>,
    next_first_seen_seq: u64,
    /// Session-level class overrides written by a matched window rule.
    ///
    /// A rule action is intent, not durable classification: the override sits
    /// in front of the classifier so a re-read cannot undo it, and a user
    /// toggle clears it so the rule never fights the user (ADR-0032). Dropped
    /// when the window disappears and never persisted.
    rule_class_overrides: BTreeMap<WindowId, WindowClass>,
}

impl KnownSpaces {
    pub fn new(config: LayoutConfig) -> Self {
        Self::with_slot_profiles(config, BTreeMap::new())
    }

    pub fn with_slot_profiles(
        config: LayoutConfig,
        profiles: BTreeMap<SpaceId, SlotProfile>,
    ) -> Self {
        Self {
            config,
            current_space: None,
            spaces: BTreeMap::new(),
            pending_profiles: profiles,
            reset_snapshots: BTreeMap::new(),
            first_seen: BTreeMap::new(),
            next_first_seen_seq: 0,
            rule_class_overrides: BTreeMap::new(),
        }
    }

    pub fn config(&self) -> &LayoutConfig {
        &self.config
    }

    pub fn set_config(&mut self, config: LayoutConfig) {
        self.config = config;
    }

    pub fn current_space(&self) -> Option<SpaceId> {
        self.current_space
    }

    pub fn known_spaces(&self) -> Vec<SpaceId> {
        self.spaces.keys().copied().collect()
    }

    pub fn ensure_space(&mut self, space: SpaceId) -> SpaceCreationOutcome {
        if self.spaces.contains_key(&space) {
            return SpaceCreationOutcome::AlreadyKnown;
        }
        let profile = self.pending_profiles.remove(&space).unwrap_or_default();
        self.spaces.insert(space, KnownSpaceState::new(profile));
        SpaceCreationOutcome::Created
    }

    pub fn switch_space(&mut self, space: SpaceId) -> KnownSpaceSwitchOutcome {
        if self.current_space == Some(space) {
            return KnownSpaceSwitchOutcome::AlreadyCurrent;
        }
        if !self.spaces.contains_key(&space) {
            return KnownSpaceSwitchOutcome::UnknownSpace;
        }
        self.current_space = Some(space);
        if let Some(state) = self.current_state_mut() {
            state.restore_focus_owner();
        }
        KnownSpaceSwitchOutcome::Switched
    }

    /// World-import seam: no Known Space is current until a confirmed Space
    /// fact selects one again. Fixtures only; see
    /// [`crate::EngineState::clear_current_space`].
    pub fn clear_current_space(&mut self) {
        self.current_space = None;
    }

    pub fn current_view(&self) -> Option<KnownSpaceView<'_>> {
        self.view(self.current_space?)
    }

    pub fn view(&self, space: SpaceId) -> Option<KnownSpaceView<'_>> {
        self.spaces.get(&space).map(|state| KnownSpaceView {
            state,
            config: &self.config,
        })
    }

    /// Returns a fresh Spine Tree projection. The returned tree is not retained
    /// by the Space and must never be used as editable state.
    pub fn tree_for_space(&self, space: SpaceId) -> Option<ContainerTree> {
        self.view(space).map(|view| view.spine_tree())
    }

    pub fn floating_layer_for_space(&self, space: SpaceId) -> Option<&FloatingLayer> {
        self.spaces.get(&space).map(|state| &state.floating_layer)
    }

    pub fn layout_memory_for_space(&self, space: SpaceId) -> Option<&LayoutMemory> {
        self.spaces.get(&space).map(|state| &state.layout_memory)
    }

    pub fn slot_profile_for_space(&self, space: SpaceId) -> Option<&SlotProfile> {
        self.spaces
            .get(&space)
            .map(|state| &state.slot_profile)
            .or_else(|| self.pending_profiles.get(&space))
    }

    pub fn slot_profiles(&self) -> BTreeMap<SpaceId, SlotProfile> {
        self.pending_profiles
            .iter()
            .chain(
                self.spaces
                    .iter()
                    .map(|(space, state)| (space, &state.slot_profile)),
            )
            .map(|(space, profile)| (*space, profile.clone()))
            .collect()
    }

    pub fn set_slot_profile(&mut self, space: SpaceId, profile: SlotProfile) -> bool {
        self.reset_snapshots.remove(&space);
        if let Some(state) = self.spaces.get_mut(&space) {
            state.slot_profile = profile;
            state.ensure_profile_for_chain();
            self.spaces.contains_key(&space)
        } else {
            self.pending_profiles.insert(space, profile);
            true
        }
    }

    pub fn set_current_slot_ratio(&mut self, slot: usize, ratio: f64) -> SlotProfileEditOutcome {
        if !SlotProfile::is_valid_ratio(ratio) {
            return SlotProfileEditOutcome::InvalidRatio;
        }
        let Some(space) = self.current_space else {
            return SlotProfileEditOutcome::NoActiveSpace;
        };
        let Some(state) = self.spaces.get_mut(&space) else {
            return SlotProfileEditOutcome::NoActiveSpace;
        };
        let editable_slots = state
            .window_chain
            .len()
            .saturating_sub(1)
            .max(state.slot_profile.ratios().len());
        if slot >= editable_slots {
            return SlotProfileEditOutcome::InvalidSlot;
        }
        state.slot_profile.set_ratio(slot, ratio);
        self.reset_snapshots.remove(&space);
        SlotProfileEditOutcome::Applied
    }

    /// Applies one focused-window ratio shortcut.
    ///
    /// The target split is the innermost split that has the focused window as a
    /// direct child. In the Spine Tree projection that is slot
    /// `min(chain_index, len - 2)`: every window except the last is the first
    /// child of its own slot, and the last window is the second child of the
    /// previous slot. The stored slot ratio always belongs to the first child,
    /// so a second-child focus reads and writes the complement.
    pub fn adjust_focused_layout_ratio(
        &mut self,
        action: LayoutRatioAction,
    ) -> SlotProfileEditOutcome {
        let Some(space) = self.current_space else {
            return SlotProfileEditOutcome::NoActiveSpace;
        };
        let Some(state) = self.spaces.get_mut(&space) else {
            return SlotProfileEditOutcome::NoActiveSpace;
        };
        let Some(window_id) = state.focus_owner.tiling_window_id() else {
            return SlotProfileEditOutcome::NoFocusedTilingWindow;
        };
        let Some((slot, focus_is_second)) = focused_ratio_slot(&state.window_chain, window_id)
        else {
            return SlotProfileEditOutcome::NoRatioNeighbour;
        };
        let ratio = state.slot_profile.ratio(slot);
        let share = focused_share(ratio, focus_is_second);
        let target_share = match action {
            LayoutRatioAction::Cycle => {
                next_ratio_preset(share, self.config.ratio_presets.as_slice())
            }
            LayoutRatioAction::Grow => {
                (share + self.config.ratio_step).clamp(RATIO_SHARE_MIN, RATIO_SHARE_MAX)
            }
            LayoutRatioAction::Shrink => {
                (share - self.config.ratio_step).clamp(RATIO_SHARE_MIN, RATIO_SHARE_MAX)
            }
        };
        let target_ratio = if focus_is_second {
            1.0 - target_share
        } else {
            target_share
        };
        state.slot_profile.set_ratio(slot, target_ratio);
        self.reset_snapshots.remove(&space);
        SlotProfileEditOutcome::Applied
    }

    pub fn reset_current_slot_profile(&mut self) -> SlotProfileEditOutcome {
        let Some(space) = self.current_space else {
            return SlotProfileEditOutcome::NoActiveSpace;
        };
        let Some(state) = self.spaces.get_mut(&space) else {
            return SlotProfileEditOutcome::NoActiveSpace;
        };
        let snapshot = state.slot_profile.clone();
        let slots = state.window_chain.len().saturating_sub(1);
        let mut reset = SlotProfile::default();
        reset.ensure_len(slots.max(snapshot.ratios().len()));
        state.slot_profile = reset;
        self.reset_snapshots.insert(space, snapshot);
        SlotProfileEditOutcome::Applied
    }

    pub fn undo_current_slot_profile_reset(&mut self) -> SlotProfileEditOutcome {
        let Some(space) = self.current_space else {
            return SlotProfileEditOutcome::NoActiveSpace;
        };
        let Some(state) = self.spaces.get_mut(&space) else {
            return SlotProfileEditOutcome::NoActiveSpace;
        };
        let Some(snapshot) = self.reset_snapshots.remove(&space) else {
            return SlotProfileEditOutcome::NoResetSnapshot;
        };
        state.slot_profile = snapshot;
        SlotProfileEditOutcome::Applied
    }

    pub fn parked_window_ids(&self) -> Vec<WindowId> {
        let mut ids = BTreeSet::new();
        for state in self.spaces.values() {
            ids.extend(state.layout_memory.parked_window_ids());
        }
        ids.into_iter().collect()
    }

    pub fn parks_real_window(&self, window_id: WindowId) -> bool {
        self.spaces
            .values()
            .any(|state| state.layout_memory.parks_real_window(window_id))
    }

    /// Every window this engine parked, with the offscreen frame it parked at
    /// and the Known Space that owns the layout memory entry. A window can be
    /// known by several Spaces mid-migration; the first Space in id order wins
    /// so the projection is deterministic.
    pub fn parked_frames(&self) -> Vec<(WindowId, Rect, SpaceId)> {
        let mut seen = BTreeSet::new();
        let mut frames = Vec::new();
        for (space, state) in &self.spaces {
            for (window_id, frame) in state.layout_memory.parked_frames() {
                if seen.insert(window_id) {
                    frames.push((window_id, frame, *space));
                }
            }
        }
        frames
    }

    /// Rewrites one parked window's remembered offscreen frame. Returns whether
    /// a Space recorded the park; a window this engine never parked is left
    /// alone.
    pub fn reanchor_parked_window(&mut self, window_id: WindowId, frame: Rect) -> bool {
        self.spaces
            .values_mut()
            .any(|state| state.layout_memory.reanchor_parked_window(window_id, frame))
    }

    pub fn focus_owner_for_space(&self, space: SpaceId) -> FocusOwner {
        self.spaces
            .get(&space)
            .map(KnownSpaceState::resolved_focus_owner)
            .unwrap_or(FocusOwner::None)
    }

    pub fn window_ids_for_space(&self, space: SpaceId) -> Vec<WindowId> {
        self.spaces
            .get(&space)
            .map(KnownSpaceState::window_ids)
            .unwrap_or_default()
    }

    pub fn contains_window_in_space(&self, space: SpaceId, window_id: WindowId) -> bool {
        self.spaces
            .get(&space)
            .is_some_and(|state| state.contains_window(window_id))
    }

    pub fn managed_window_ids(&self) -> Vec<WindowId> {
        let mut ids = BTreeSet::new();
        for state in self.spaces.values() {
            ids.extend(state.window_ids());
        }
        ids.into_iter().collect()
    }

    pub fn tiling_window_ids(&self) -> Vec<WindowId> {
        let mut ids = BTreeSet::new();
        for state in self.spaces.values() {
            ids.extend(state.window_chain.window_ids());
        }
        ids.into_iter().collect()
    }

    pub fn contains_window(&self, window_id: WindowId) -> bool {
        self.spaces
            .values()
            .any(|state| state.contains_window(window_id))
    }

    pub fn is_floating_container(&self, window_id: WindowId) -> bool {
        self.spaces
            .values()
            .any(|state| state.floating_layer.contains(window_id))
    }

    pub fn container_window_ids(
        &self,
        space: SpaceId,
        container_id: ContainerId,
    ) -> Option<Vec<WindowId>> {
        self.spaces
            .get(&space)?
            .container_window_ids(container_id, &self.config)
    }

    pub fn window_space(&self, window_id: WindowId) -> Option<SpaceId> {
        self.spaces
            .iter()
            .find_map(|(space, state)| state.contains_window(window_id).then_some(*space))
    }

    pub fn focus_owner(&self) -> FocusOwner {
        self.current_state()
            .map(|state| state.focus_owner)
            .unwrap_or(FocusOwner::None)
    }

    pub fn focused_window_id(&self) -> Option<WindowId> {
        self.current_view()
            .and_then(|view| view.focused_window_id())
    }

    pub fn maximize_for_space(&self, space: SpaceId) -> Option<&MaximizeState> {
        self.spaces.get(&space)?.maximize.as_ref()
    }

    pub fn maximize_target(&self) -> Option<WindowId> {
        self.current_view().and_then(|view| view.maximize_target())
    }

    pub fn is_maximizing(&self) -> bool {
        self.current_view().is_some_and(|view| view.is_maximizing())
    }

    pub fn start_maximize(
        &mut self,
        target: WindowId,
        target_return_frame: Rect,
        parked_return_frames: BTreeMap<WindowId, Rect>,
    ) -> Option<MaximizeState> {
        self.current_state_mut()?
            .start_maximize(target, target_return_frame, parked_return_frames)
    }

    pub fn stop_maximize(&mut self) -> Option<MaximizeExit> {
        self.current_state_mut()?.stop_maximize()
    }

    /// Ends Maximize in a named Known Space without switching the active
    /// Space. Lifecycle exits can target a display or Space that is no longer
    /// current when the event arrives.
    pub fn stop_maximize_in_space(&mut self, space: SpaceId) -> Option<MaximizeExit> {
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

    /// World-import seam retained for deterministic probes. It imports the
    /// leaf order into the Window Chain; no Container Tree is retained.
    pub fn set_tree_root(&mut self, root: Option<ContainerNode>) -> ActiveSpaceOutcome {
        let windows = root
            .as_ref()
            .map(ContainerNode::all_leaves)
            .unwrap_or_default()
            .into_iter()
            .map(|(_, window_id)| window_id)
            .collect::<Vec<_>>();
        let imported_profile = root
            .as_ref()
            .map(|root| profile_from_tree(root, windows.len()))
            .unwrap_or_default();
        let entries = windows
            .into_iter()
            .map(|window_id| WindowChainEntry {
                window_id,
                first_seen_seq: self.assign_first_seen(window_id),
            })
            .collect();
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.window_chain = WindowChain::from_entries(entries);
        state.slot_profile = imported_profile;
        state.ensure_profile_for_chain();
        state.focus_first_tiling_or_clear();
        ActiveSpaceOutcome::Applied
    }

    pub fn set_focused_node(&mut self, node_id: Option<NodeId>) -> ActiveSpaceOutcome {
        let config = self.config.clone();
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        let window_id = node_id.and_then(|node_id| state.window_for_node(node_id, &config));
        state.focus_owner = window_id
            .map(FocusOwner::Tiling)
            .unwrap_or(FocusOwner::None);
        ActiveSpaceOutcome::Applied
    }

    pub fn set_focused_window(&mut self, window_id: Option<WindowId>) -> ActiveSpaceOutcome {
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.focus_owner = window_id
            .filter(|window_id| state.window_chain.contains(*window_id))
            .map(FocusOwner::Tiling)
            .unwrap_or(FocusOwner::None);
        ActiveSpaceOutcome::Applied
    }

    pub fn retile(&mut self, window_ids: &[WindowId], _screen_bounds: Rect) -> ActiveSpaceOutcome {
        let floating = self
            .current_state()
            .map(|state| {
                state
                    .floating_layer
                    .order()
                    .iter()
                    .copied()
                    .collect::<BTreeSet<_>>()
            })
            .unwrap_or_default();
        let entries = window_ids
            .iter()
            .copied()
            .filter(|window_id| !floating.contains(window_id))
            .map(|window_id| WindowChainEntry {
                window_id,
                first_seen_seq: self.assign_first_seen(window_id),
            })
            .collect::<Vec<_>>();
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.window_chain = WindowChain::from_entries(entries);
        state.ensure_profile_for_chain();
        state.layout_memory.clear();
        state.focus_first_tiling_or_clear();
        ActiveSpaceOutcome::Applied
    }

    pub fn insert_dwindle(
        &mut self,
        window_ids: &[WindowId],
        _screen_bounds: Rect,
    ) -> ActiveSpaceOutcome {
        let existing = self
            .current_state()
            .map(|state| {
                state
                    .window_chain
                    .window_ids()
                    .into_iter()
                    .collect::<BTreeSet<_>>()
            })
            .unwrap_or_default();
        let discovered = window_ids
            .iter()
            .copied()
            .filter(|window_id| !existing.contains(window_id))
            .map(|window_id| WindowChainEntry {
                window_id,
                first_seen_seq: self.assign_first_seen(window_id),
            })
            .collect::<Vec<_>>();
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.window_chain.append_discovered(discovered);
        state.ensure_profile_for_chain();
        if let Some(last) = window_ids.last().copied()
            && state.window_chain.contains(last)
        {
            state.focus_tiling_window(last);
        }
        ActiveSpaceOutcome::Applied
    }

    pub fn add_floating_window(&mut self, window_id: WindowId) -> ActiveSpaceOutcome {
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.remove_tiling_window(window_id);
        state.floating_layer.add(window_id);
        state.user_floating.insert(window_id);
        ActiveSpaceOutcome::Applied
    }

    /// Reconciles a same-round batch in desktop snapshot order. New eligible
    /// windows are inserted after the then-current focus, so the last inserted
    /// window owns focus.
    pub fn reconcile_live_windows(
        &mut self,
        live_windows: &[LiveWindow],
        _screen_bounds: Rect,
    ) -> Vec<LiveWindowReconcileOutcome> {
        let Some(space) = self.current_space else {
            return Vec::new();
        };
        let existing = self
            .spaces
            .get(&space)
            .map(|state| {
                state
                    .window_chain
                    .entries()
                    .iter()
                    .map(|entry| (entry.window_id, entry.first_seen_seq))
                    .collect::<BTreeMap<_, _>>()
            })
            .unwrap_or_default();
        let departure_slots = self
            .spaces
            .get(&space)
            .map(|state| state.departure_slots.clone())
            .unwrap_or_default();
        let mut discovered = Vec::new();
        for (snapshot_index, live) in live_windows.iter().enumerate() {
            if existing.contains_key(&live.id()) {
                continue;
            }
            let seq = if let Some(sequence) = self.first_seen.get(&live.id()).copied() {
                sequence
            } else {
                let sequence = self.next_first_seen_seq;
                self.next_first_seen_seq += 1;
                self.first_seen.insert(live.id(), sequence);
                sequence
            };
            discovered.push((seq, snapshot_index, live.id()));
        }
        discovered.sort_by_key(|(seq, snapshot_index, window_id)| {
            departure_slots
                .get(window_id)
                .map_or((1, 0, *seq, *snapshot_index), |slot| {
                    (0, *slot, *seq, *snapshot_index)
                })
        });
        let arrival_order = discovered
            .into_iter()
            .enumerate()
            .map(|(order, (_, _, window_id))| (window_id, order))
            .collect::<BTreeMap<_, _>>();
        let mut ordered = live_windows.iter().collect::<Vec<_>>();
        ordered.sort_by_key(|live| arrival_order.get(&live.id()).copied().unwrap_or(usize::MAX));
        ordered
            .into_iter()
            .map(|live| self.reconcile_live_window_outcome(live))
            .collect()
    }

    pub fn reconcile_live_window(
        &mut self,
        live: &LiveWindow,
        _screen_bounds: Rect,
    ) -> Option<WindowClass> {
        self.reconcile_live_window_outcome(live).class
    }

    fn reconcile_live_window_outcome(&mut self, live: &LiveWindow) -> LiveWindowReconcileOutcome {
        let Some(space) = self.current_space else {
            return LiveWindowReconcileOutcome {
                window_id: live.id(),
                class: None,
                restored_slot: None,
            };
        };
        self.reconcile_live_window_in_space_outcome(space, live)
    }

    /// Classify and insert one window into `space`, whether or not that Space
    /// is the current one.
    ///
    /// The appeared-window fast path writes into the Space a live membership
    /// read names, which on a multi-display desk is often not the Space the
    /// engine currently models. Going through the same per-window decision as
    /// a reconcile pass keeps classification, first-seen ordering and departure
    /// slot restoration identical; only the traversal that surrounds it is
    /// skipped.
    pub fn reconcile_live_window_in_space(
        &mut self,
        space: SpaceId,
        live: &LiveWindow,
        _screen_bounds: Rect,
    ) -> Option<WindowClass> {
        self.reconcile_live_window_in_space_outcome(space, live)
            .class
    }

    fn reconcile_live_window_in_space_outcome(
        &mut self,
        space: SpaceId,
        live: &LiveWindow,
    ) -> LiveWindowReconcileOutcome {
        let window_id = live.id();
        let tiling_eligible = live.is_tiling_eligible();
        let already_in_chain = self
            .spaces
            .get(&space)
            .is_some_and(|state| state.window_chain.contains(window_id));
        let sequence = (!already_in_chain).then(|| self.assign_first_seen(window_id));
        let rule_override = self.rule_class_overrides.get(&window_id).copied();
        let Some(state) = self.spaces.get_mut(&space) else {
            return LiveWindowReconcileOutcome {
                window_id,
                class: None,
                restored_slot: None,
            };
        };
        let facts = WindowFacts::from(live);
        let class = if let Some(rule_class) = rule_override {
            rule_class
        } else if state.user_floating.contains(&window_id) {
            state.floating_layer.record_class(
                window_id,
                WindowClass::Floating,
                facts,
                live.is_resizable,
            );
            WindowClass::Floating
        } else {
            let mut classified = state
                .floating_layer
                .classify(window_id, facts, live.is_resizable);
            if classified == WindowClass::Tiled && !tiling_eligible {
                classified = WindowClass::Floating;
            }
            // ADR-0032: a read that carried no Accessibility facts is a
            // missing fact, not a window saying it is no longer tiled. An
            // existing chain member stays where it is until a readable read
            // answers; the next pass corrects it either way. A window the
            // pass has not seen before still has to earn a slot from readable
            // facts, so it keeps the conservative floating default.
            if classified == WindowClass::Floating
                && already_in_chain
                && !live.has_accessibility_facts()
            {
                WindowClass::Tiled
            } else {
                classified
            }
        };
        let restored_slot = match class {
            WindowClass::Tiled => {
                state.user_floating.remove(&window_id);
                state.floating_layer.remove(window_id);
                if !state.window_chain.contains(window_id) {
                    let restored_slot =
                        state.insert_tiling_window_with_restore(window_id, sequence.unwrap_or(0));
                    state.layout_memory.forget(window_id);
                    restored_slot
                } else {
                    None
                }
            }
            WindowClass::Floating => {
                let focus_before = state.focus_owner;
                state.remove_tiling_window(window_id);
                if !state.floating_layer.contains(window_id) {
                    state.floating_layer.add(window_id);
                }
                let maximizes_this_window = state
                    .maximize
                    .as_ref()
                    .is_some_and(|maximize| maximize.target == window_id);
                if maximizes_this_window {
                    state.focus_owner = FocusOwner::Floating(window_id);
                } else if state.maximize.is_some() {
                    state.focus_owner = focus_before;
                    state.restore_focus_owner();
                } else if state.focus_owner == FocusOwner::None {
                    state.focus_owner = FocusOwner::Floating(window_id);
                }
                None
            }
            WindowClass::Ignored => {
                state.forget_window(window_id);
                None
            }
        };
        LiveWindowReconcileOutcome {
            window_id,
            class: Some(class),
            restored_slot,
        }
    }

    /// The one write a settled layout pass would owe `window_id` in `space`.
    ///
    /// `limits` and `live_frame` come from a direct read of that window, so
    /// this answers while the whole-session snapshot generation is still
    /// invalidated. The target is the same `compute_layout` /
    /// `evaluate_window_state_with_frame` decision a reconcile makes; the
    /// "already in place" test is the same tolerance rule, which is what makes
    /// the following settled pass skip the write instead of repeating it.
    pub fn planned_window_write(
        &self,
        space: SpaceId,
        window_id: WindowId,
        limits: WindowLimits,
        live_frame: Option<Rect>,
        screen_bounds: Rect,
    ) -> Option<crate::PlannedWindowWrite> {
        let tree = self.spaces.get(&space)?.spine_tree(&self.config);
        let (node_id, _) = tree.find_leaf(window_id)?;
        let container_rect = *tree.compute_layout(screen_bounds).get(&node_id)?;
        crate::planned_window_write(
            limits,
            live_frame,
            container_rect,
            screen_bounds,
            &self.config,
        )
    }

    pub fn touch_floating_recency(&mut self, window_id: WindowId) {
        if let Some(state) = self.current_state_mut()
            && state.floating_layer.contains(window_id)
        {
            state.floating_layer.touch_recency(window_id);
        }
    }

    pub fn focus_floating_window(&mut self, window_id: WindowId) -> bool {
        let Some(state) = self.current_state_mut() else {
            return false;
        };
        if !state.floating_layer.contains(window_id) {
            return false;
        }
        state.focus_owner = FocusOwner::Floating(window_id);
        state.floating_layer.touch_recency(window_id);
        true
    }

    pub fn toggle_floating(&mut self, _screen_bounds: Rect) -> Option<WindowClass> {
        let focused_float = self.current_state()?.focus_owner.floating_window_id();
        if let Some(window_id) = focused_float {
            let seq = self
                .first_seen
                .get(&window_id)
                .copied()
                .unwrap_or(self.next_first_seen_seq);
            self.rule_class_overrides.remove(&window_id);
            let state = self.current_state_mut()?;
            if !state.floating_layer.contains(window_id) {
                state.recover_floating_focus();
                return None;
            }
            state.floating_layer.remove(window_id);
            state.user_floating.remove(&window_id);
            state.insert_tiling_window(window_id, seq);
            state.layout_memory.forget(window_id);
            return Some(WindowClass::Tiled);
        }

        let window_id = {
            let state = self.current_state()?;
            state
                .focus_owner
                .tiling_window_id()
                .or_else(|| state.window_chain.window_ids().first().copied())?
        };
        self.rule_class_overrides.remove(&window_id);
        let state = self.current_state_mut()?;
        state.remove_tiling_window(window_id);
        state.floating_layer.add(window_id);
        state.user_floating.insert(window_id);
        state.focus_owner = FocusOwner::Floating(window_id);
        Some(WindowClass::Floating)
    }

    /// Records the class a matched rule action asked for. The classifier reads
    /// it before its own facts, so a re-read cannot pull the window back.
    pub fn set_rule_class_override(&mut self, window_id: WindowId, class: WindowClass) {
        self.rule_class_overrides.insert(window_id, class);
    }

    pub fn clear_rule_class_override(&mut self, window_id: WindowId) -> Option<WindowClass> {
        self.rule_class_overrides.remove(&window_id)
    }

    pub fn rule_class_override(&self, window_id: WindowId) -> Option<WindowClass> {
        self.rule_class_overrides.get(&window_id).copied()
    }

    /// Drop overrides for windows that no longer exist. Only call this with an
    /// inventory that was actually read (ADR-0032).
    pub fn retain_rule_class_overrides(&mut self, open: &BTreeSet<WindowId>) {
        self.rule_class_overrides
            .retain(|window_id, _| open.contains(window_id));
    }

    /// The user toggled a window a rule had marked `ignore`.
    ///
    /// The override is cleared and the window is adopted as user-floating: the
    /// first toggle of an unmanaged window starts managing it, and later
    /// toggles follow the ordinary tiling/floating cycle. Returns `None` when
    /// the window was not ignored by a rule or no Space is current.
    pub fn adopt_rule_ignored_window(&mut self, window_id: WindowId) -> Option<WindowClass> {
        if self.rule_class_overrides.get(&window_id) != Some(&WindowClass::Ignored) {
            return None;
        }
        self.rule_class_overrides.remove(&window_id);
        let state = self.current_state_mut()?;
        state.remove_tiling_window(window_id);
        state.floating_layer.add(window_id);
        state.user_floating.insert(window_id);
        state.focus_owner = FocusOwner::Floating(window_id);
        Some(WindowClass::Floating)
    }

    pub fn focus_command(
        &mut self,
        command: FocusCommand,
        floating_entry: Option<WindowId>,
    ) -> Option<bool> {
        let config = self.config.clone();
        let state = self.current_state_mut()?;
        let previous = state.focus_owner;

        if state.focus_owner.floating_window_id().is_some() {
            match command {
                FocusCommand::Floating => {
                    if let Some(window_id) =
                        floating_entry.or_else(|| state.floating_layer.entry_point())
                    {
                        state.focus_owner = FocusOwner::Floating(window_id);
                        state.floating_layer.touch_recency(window_id);
                    }
                }
                FocusCommand::Tiling => state.focus_first_tiling_or_clear(),
                FocusCommand::ToggleLayer => state.focus_first_tiling(),
                FocusCommand::First => state.focus_first_tiling(),
                FocusCommand::Last => state.focus_last_tiling(),
                FocusCommand::Left
                | FocusCommand::Right
                | FocusCommand::Up
                | FocusCommand::Down
                | FocusCommand::Next
                | FocusCommand::Prev => {}
            }
            return Some(state.focus_owner != previous);
        }

        match command {
            FocusCommand::Floating => {
                if let Some(window_id) =
                    floating_entry.or_else(|| state.floating_layer.entry_point())
                {
                    state.focus_owner = FocusOwner::Floating(window_id);
                    state.floating_layer.touch_recency(window_id);
                }
            }
            FocusCommand::Tiling => state.focus_first_tiling_or_clear(),
            FocusCommand::ToggleLayer => {
                if let Some(window_id) =
                    floating_entry.or_else(|| state.floating_layer.entry_point())
                {
                    state.focus_owner = FocusOwner::Floating(window_id);
                    state.floating_layer.touch_recency(window_id);
                }
            }
            FocusCommand::Left | FocusCommand::Right | FocusCommand::Up | FocusCommand::Down => {
                if let Some(window_id) =
                    directional_chain_neighbour(state, &config, command.direction()?, true)
                {
                    state.focus_owner = FocusOwner::Tiling(window_id);
                }
            }
            FocusCommand::Next => {
                if let Some(index) = state
                    .focus_owner
                    .tiling_window_id()
                    .and_then(|window_id| state.window_chain.position(window_id))
                {
                    let ids = state.window_chain.window_ids();
                    if let Some(window_id) = ids.get(index + 1) {
                        state.focus_owner = FocusOwner::Tiling(*window_id);
                    }
                }
            }
            FocusCommand::Prev => {
                if let Some(index) = state
                    .focus_owner
                    .tiling_window_id()
                    .and_then(|window_id| state.window_chain.position(window_id))
                {
                    let ids = state.window_chain.window_ids();
                    if let Some(window_id) =
                        index.checked_sub(1).and_then(|previous| ids.get(previous))
                    {
                        state.focus_owner = FocusOwner::Tiling(*window_id);
                    }
                }
            }
            FocusCommand::First => state.focus_first_tiling(),
            FocusCommand::Last => state.focus_last_tiling(),
        }
        Some(state.focus_owner != previous)
    }

    pub fn remove_window(&mut self, window_id: WindowId) -> ActiveSpaceOutcome {
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.forget_window(window_id);
        ActiveSpaceOutcome::Applied
    }

    pub fn forget_window_in_other_spaces(&mut self, window_id: WindowId, keep: SpaceId) -> bool {
        self.forget_windows_in_other_spaces(&[window_id], keep)
    }

    pub fn forget_windows_in_other_spaces(
        &mut self,
        window_ids: &[WindowId],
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

    pub fn remove_from_space(&mut self, space: SpaceId, window_id: WindowId) -> bool {
        let Some(state) = self.spaces.get_mut(&space) else {
            return false;
        };
        state.forget_window(window_id);
        true
    }

    pub fn remove_windows_from_space(&mut self, space: SpaceId, window_ids: &[WindowId]) -> bool {
        let Some(state) = self.spaces.get_mut(&space) else {
            return false;
        };
        state.forget_windows(window_ids);
        true
    }

    pub fn insert_into_space(
        &mut self,
        space: SpaceId,
        window_id: WindowId,
        _screen_bounds: Rect,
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
            state.insert_tiling_window(window_id, seq);
            state.layout_memory.forget(window_id);
        }
        true
    }

    pub fn insert_floating_into_space(&mut self, space: SpaceId, window_id: WindowId) -> bool {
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
                    staged_target.insert_tiling_window(*window_id, seq);
                    staged_target.layout_memory.forget(*window_id);
                }
            }
            ContainerId::Floating(window_id) => {
                staged_target.floating_layer.add(window_id);
                staged_target.focus_owner = FocusOwner::Floating(window_id);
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
        window_id: WindowId,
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
    pub fn window_container_id(&self, window_id: WindowId) -> Option<(SpaceId, ContainerId)> {
        let space = self.window_space(window_id)?;
        let state = self.spaces.get(&space)?;
        if state.floating_layer.contains(window_id) {
            return Some((space, ContainerId::floating(window_id)));
        }
        let (node_id, _) = state.spine_tree(&self.config).find_leaf(window_id)?;
        Some((space, ContainerId::tiling(node_id)))
    }

    pub fn adjust_ratio(
        &mut self,
        split_id: NodeId,
        _child_index: usize,
        delta: f64,
        min_size: Size,
        parent_rect: Rect,
    ) -> bool {
        let Some(space) = self.current_space else {
            return false;
        };
        let Some(state) = self.current_state_mut() else {
            return false;
        };
        let Some(slot) = spine_slot_for_split_id(split_id) else {
            return false;
        };
        if slot >= state.window_chain.len().saturating_sub(1) {
            return false;
        }
        // The spine split for `slot` alternates orientation with depth, and
        // the drag supplies that split's rect, so `min_container_size` maps
        // to the ratio range the split may occupy on each side of the handle.
        let minimum = match spine_split_orientation(slot) {
            SplitOrientation::Horizontal if parent_rect.size.width > 0.0 => {
                min_size.width / parent_rect.size.width
            }
            SplitOrientation::Vertical if parent_rect.size.height > 0.0 => {
                min_size.height / parent_rect.size.height
            }
            _ => 0.0,
        };
        let changed = state.slot_profile.adjust_ratio(slot, delta, minimum);
        if changed {
            self.reset_snapshots.remove(&space);
        }
        changed
    }

    pub fn swap_windows(&mut self, first: WindowId, second: WindowId) -> bool {
        let Some(state) = self.current_state_mut() else {
            return false;
        };
        let mut entries = state.window_chain.entries().to_vec();
        let Some(first_index) = entries.iter().position(|entry| entry.window_id == first) else {
            return false;
        };
        let Some(second_index) = entries.iter().position(|entry| entry.window_id == second) else {
            return false;
        };
        entries.swap(first_index, second_index);
        state.window_chain = WindowChain::from_entries(entries);
        true
    }

    /// Moves an existing Window Chain entry to an exact slot. Slots are
    /// interpreted against the pre-move chain, so `len - 1` and `len` both
    /// address the final position. Window membership and Slot Profile are
    /// unchanged; an unknown window or out-of-range slot is rejected atomically.
    pub fn insert_window(
        &mut self,
        window_id: WindowId,
        slot: usize,
    ) -> Result<usize, WindowInsertError> {
        let Some(state) = self.current_state_mut() else {
            return Err(WindowInsertError::NoActiveSpace);
        };
        if slot > state.window_chain.len() {
            return Err(WindowInsertError::InvalidSlot);
        }
        let mut entries = state.window_chain.entries().to_vec();
        let Some(existing) = entries
            .iter()
            .position(|entry| entry.window_id == window_id)
        else {
            return Err(WindowInsertError::UnknownWindow);
        };
        let entry = entries.remove(existing);
        let inserted = slot.min(entries.len());
        entries.insert(inserted, entry);
        state.window_chain = WindowChain::from_entries(entries);
        Ok(inserted)
    }

    pub fn insert_focused_at_edge(&mut self, edge: ChainEdge) -> Result<usize, WindowInsertError> {
        let Some(state) = self.current_state() else {
            return Err(WindowInsertError::NoActiveSpace);
        };
        let window_id = state
            .focus_owner
            .tiling_window_id()
            .ok_or(WindowInsertError::NoFocusedWindow)?;
        let slot = match edge {
            ChainEdge::First => 0,
            ChainEdge::Last => state.window_chain.len(),
        };
        self.insert_window(window_id, slot)
    }

    pub fn swap_focused(&mut self, direction: FocusDirection) -> ContainerSwapOutcome {
        self.swap_focused_window(direction)
    }

    pub fn swap_focused_window(&mut self, direction: FocusDirection) -> ContainerSwapOutcome {
        let Some(state) = self.current_state() else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NoFocusedContainer);
        };
        let Some(source_window) = state.focus_owner.tiling_window_id() else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::UnsupportedContainer);
        };
        let Some(target_window) =
            directional_chain_neighbour(state, &self.config, direction, false)
        else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NoNeighbour);
        };
        let source_id = state
            .window_chain
            .position(source_window)
            .map(spine_leaf_id)
            .unwrap_or(NodeId(0));
        let target_id = state
            .window_chain
            .position(target_window)
            .map(spine_leaf_id)
            .unwrap_or(NodeId(0));
        if self.swap_windows(source_window, target_window) {
            ContainerSwapOutcome::Swapped {
                container_a: source_id,
                container_b: target_id,
            }
        } else {
            ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound)
        }
    }

    pub fn swap_containers(
        &mut self,
        container_a: ContainerId,
        container_b: ContainerId,
    ) -> ContainerSwapOutcome {
        let (ContainerId::Tiling(node_a), ContainerId::Tiling(node_b)) = (container_a, container_b)
        else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::UnsupportedContainer);
        };
        if node_a == node_b {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::SameContainer);
        }
        let Some(state) = self.current_state() else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NoFocusedContainer);
        };
        let Some(windows_a) = state.container_window_ids(container_a, &self.config) else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound);
        };
        let Some(windows_b) = state.container_window_ids(container_b, &self.config) else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound);
        };
        let set_a = windows_a.iter().copied().collect::<BTreeSet<_>>();
        if windows_b.iter().any(|window_id| set_a.contains(window_id)) {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::OverlappingSubtrees);
        }
        let Some(state) = self.current_state_mut() else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound);
        };
        let chain_windows = state.window_chain.window_ids();
        let Some(first_start) = chain_windows
            .iter()
            .position(|window_id| *window_id == windows_a[0])
        else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound);
        };
        let Some(second_start) = chain_windows
            .iter()
            .position(|window_id| *window_id == windows_b[0])
        else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound);
        };
        let entries = state.window_chain.entries().to_vec();
        let (first_start, first_windows, second_start, second_windows) =
            if first_start < second_start {
                (first_start, windows_a, second_start, windows_b)
            } else {
                (second_start, windows_b, first_start, windows_a)
            };
        let first_len = first_windows.len();
        let second_len = second_windows.len();
        let mut swapped = Vec::with_capacity(entries.len());
        swapped.extend_from_slice(&entries[..first_start]);
        swapped.extend(
            entries[second_start..second_start + second_len]
                .iter()
                .copied(),
        );
        swapped.extend_from_slice(&entries[first_start + first_len..second_start]);
        swapped.extend(
            entries[first_start..first_start + first_len]
                .iter()
                .copied(),
        );
        swapped.extend_from_slice(&entries[second_start + second_len..]);
        state.window_chain = WindowChain::from_entries(swapped);
        ContainerSwapOutcome::Swapped {
            container_a: node_a,
            container_b: node_b,
        }
    }

    /// The layout pass's per-Space state: the current (or named) Known
    /// Space's Spine Tree and Layout Memory, assembled for a layout pass.
    /// `None` means the Space has no state yet; callers decide what an
    /// absent Space means instead of running a pass over nothing.
    pub fn layout_pass_state(
        &mut self,
        space: Option<SpaceId>,
    ) -> Option<(ContainerTree, &mut LayoutMemory)> {
        let config = self.config.clone();
        let state = match space {
            Some(space) => self.spaces.get_mut(&space)?,
            None => self.current_state_mut()?,
        };
        let tree = state.spine_tree(&config);
        Some((tree, &mut state.layout_memory))
    }

    /// Land one finished transition timeline in the named Known Space. The
    /// window's remembered effect records the target only when the two-leg
    /// write lands; a refusal leaves the cover up for reconcile to converge.
    // Mirrors the domain landing's parameter list (restore.rs precedent).
    #[allow(clippy::too_many_arguments)]
    pub fn land_transition_window(
        &mut self,
        space: SpaceId,
        window_id: WindowId,
        target: Rect,
        screen_bounds: Rect,
        offscreen_corner: crate::OffscreenCorner,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> bool {
        let Some(state) = self.spaces.get_mut(&space) else {
            return false;
        };
        crate::land_transition_window(
            window_id,
            crate::LayoutEffect::PlaceRealWindow(target),
            screen_bounds,
            offscreen_corner,
            writer,
            diagnostics,
            standins,
            &mut state.layout_memory,
        )
    }

    /// [`Self::land_transition_window`] for a window whose Space is no longer
    /// visible (ticket 06): the same landing through the off-Space locator.
    // Mirrors the domain landing's parameter list (restore.rs precedent).
    #[allow(clippy::too_many_arguments)]
    pub fn land_transition_window_off_space(
        &mut self,
        space: SpaceId,
        window_id: WindowId,
        target: Rect,
        screen_bounds: Rect,
        offscreen_corner: crate::OffscreenCorner,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> bool {
        let Some(state) = self.spaces.get_mut(&space) else {
            return false;
        };
        crate::land_transition_window_off_space(
            window_id,
            crate::LayoutEffect::PlaceRealWindow(target),
            screen_bounds,
            offscreen_corner,
            writer,
            diagnostics,
            standins,
            &mut state.layout_memory,
        )
    }

    /// Applies a Maximize exit plan to a named Known Space. The plan is already
    /// resolved from the Window Chain and recorded constraints, so this reads no
    /// live window facts and never waits for an Accessibility generation.
    pub fn apply_maximize_exit_placements(
        &mut self,
        space: SpaceId,
        placements: &[crate::MaximizeExitPlacement],
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        let Some(state) = self.spaces.get_mut(&space) else {
            return LayoutPassReport::default();
        };
        crate::apply_maximize_exit_placements(
            placements,
            writer,
            diagnostics,
            standins,
            &mut state.layout_memory,
        )
    }

    pub fn apply_maximize_layout(
        &mut self,
        screen_bounds: Rect,
        desktop: &dyn WindowReading,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        let config = self.config.clone();
        let Some(state) = self.current_state_mut() else {
            return LayoutPassReport::default();
        };
        let Some(maximize) = state.maximize.clone() else {
            return LayoutPassReport::default();
        };
        let window_ids = state.window_ids();
        let mut parked_return_frames = maximize.parked_return_frames.clone();
        let report = crate::apply_maximize_layout(
            crate::MaximizeLayoutContext {
                window_ids: &window_ids,
                target: maximize.target,
                screen_bounds,
                config: &config,
                desktop,
                writer,
                diagnostics,
                parked_return_frames: &mut parked_return_frames,
            },
            &mut state.layout_memory,
            standins,
        );
        if let Some(maximize) = &mut state.maximize {
            maximize.parked_return_frames = parked_return_frames;
        }
        report
    }

    pub fn clear_current_layout_memory(&mut self) -> ActiveSpaceOutcome {
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.layout_memory.clear();
        ActiveSpaceOutcome::Applied
    }

    pub fn clear_all_layout_memory(&mut self) {
        for state in self.spaces.values_mut() {
            state.layout_memory.clear();
        }
    }

    /// Drop the stalled-write episodes of every Known Space so the next pass
    /// reads their live frames again. Manual Reconcile owns this: the bounded
    /// retry stops rewriting a clamped window until its target changes, and an
    /// explicit user request is the escape hatch (ADR-0006 revision 8).
    pub fn rearm_clamped_layout_windows(&mut self) {
        for state in self.spaces.values_mut() {
            state.layout_memory.rearm_clamped_windows();
        }
    }

    fn assign_first_seen(&mut self, window_id: WindowId) -> u64 {
        if let Some(sequence) = self.first_seen.get(&window_id) {
            return *sequence;
        }
        let sequence = self.next_first_seen_seq;
        self.next_first_seen_seq += 1;
        self.first_seen.insert(window_id, sequence);
        sequence
    }

    fn current_state(&self) -> Option<&KnownSpaceState> {
        self.spaces.get(&self.current_space?)
    }

    fn current_state_mut(&mut self) -> Option<&mut KnownSpaceState> {
        let space = self.current_space?;
        self.spaces.get_mut(&space)
    }
}

/// Returns the Slot Profile slot whose split separates the focused window from
/// its direct neighbour, and whether the focused window is that split's second
/// child. `None` means the chain has no adjacent split.
fn focused_ratio_slot(chain: &WindowChain, window_id: WindowId) -> Option<(usize, bool)> {
    let index = chain.position(window_id)?;
    let last = chain.len().checked_sub(1)?;
    if index == last {
        last.checked_sub(1).map(|slot| (slot, true))
    } else {
        Some((index, false))
    }
}

/// A slot ratio always belongs to the first child; a second-child focus owns
/// the complement.
fn focused_share(ratio: f64, focus_is_second: bool) -> f64 {
    if focus_is_second { 1.0 - ratio } else { ratio }
}

const RATIO_PRESET_EPSILON: f64 = 1e-9;

/// The next preset strictly above the current share, wrapping to the first.
fn next_ratio_preset(share: f64, presets: &[f64]) -> f64 {
    presets
        .iter()
        .copied()
        .find(|preset| *preset > share + RATIO_PRESET_EPSILON)
        .or_else(|| presets.first().copied())
        .unwrap_or(share)
}

fn profile_from_tree(root: &ContainerNode, window_count: usize) -> SlotProfile {
    let mut ratios = Vec::new();
    let mut node = root;
    for _ in 0..window_count.saturating_sub(1) {
        let ContainerNode::Split {
            children,
            ratios: weights,
            ..
        } = node
        else {
            break;
        };
        if children.len() < 2 || weights.len() < 2 {
            break;
        }
        let sum = weights.iter().sum::<f64>();
        if sum > 0.0 {
            ratios.push((weights[0] / sum).clamp(0.000_001, 0.999_999));
        }
        node = &children[1];
    }
    SlotProfile::from_ratios(ratios).unwrap_or_default()
}

fn directional_chain_neighbour(
    state: &KnownSpaceState,
    config: &LayoutConfig,
    direction: FocusDirection,
    allow_wrapping: bool,
) -> Option<WindowId> {
    let focused = state.focus_owner.tiling_window_id()?;
    let mut layout_config = config.clone();
    if !allow_wrapping {
        layout_config.focus_wrapping = FocusWrapping::Off;
    }
    let tree = state.spine_tree(&layout_config);
    let (node_id, _) = tree.find_leaf(focused)?;
    tree.get_tree_next(tree.find_node(node_id)?, direction)
        .and_then(|node| node.all_leaves().first().map(|(_, window_id)| *window_id))
}

#[cfg(test)]
mod tests;
