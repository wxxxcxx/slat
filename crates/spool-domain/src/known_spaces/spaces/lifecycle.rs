use super::super::state::KnownSpaceState;
use super::super::types::{KnownSpaceSwitchOutcome, SpaceCreationOutcome};
use super::super::view::KnownSpaceView;
use crate::{
    ContainerTree, FloatingLayer, LayoutConfig, LayoutMemory, SlotProfile, SpaceId, WindowClass,
    WindowId,
};
use std::collections::BTreeMap;

/// The current Known Space and every known [`KnownSpaceState`].
#[derive(Debug, Clone, PartialEq)]
pub struct KnownSpaces {
    pub(super) config: LayoutConfig,
    pub(super) current_space: Option<SpaceId>,
    pub(super) spaces: BTreeMap<SpaceId, KnownSpaceState>,
    pub(super) pending_profiles: BTreeMap<SpaceId, SlotProfile>,
    pub(super) reset_snapshots: BTreeMap<SpaceId, SlotProfile>,
    pub(super) first_seen: BTreeMap<WindowId, u64>,
    pub(super) next_first_seen_seq: u64,
    /// Session-level class overrides written by a matched window rule.
    ///
    /// A rule action is intent, not durable classification: the override sits
    /// in front of the classifier so a re-read cannot undo it, and a user
    /// toggle clears it so the rule never fights the user (ADR-0032). Dropped
    /// when the window disappears and never persisted.
    pub(super) rule_class_overrides: BTreeMap<WindowId, WindowClass>,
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

    /// Layout configuration is engine-level: every Known Space observes the
    /// new configuration, and later Known Spaces inherit it.
    pub fn update_layout_config(&mut self, update: impl FnOnce(&mut LayoutConfig)) {
        let mut config = self.config.clone();
        update(&mut config);
        self.config = config;
    }

    pub fn current_space(&self) -> Option<SpaceId> {
        self.current_space
    }

    pub fn known_spaces(&self) -> Vec<SpaceId> {
        self.spaces.keys().copied().collect()
    }

    /// The Space's 1-based position in the Known Spaces order, plus the total
    /// number of Known Spaces.
    ///
    /// The Toast's `3 / 4` hint reads this pair (`.scratch/toast/spec.md`):
    /// the order is the engine's own Known Space list, never a display-local
    /// index, so a multi-display switch still names one consistent sequence.
    /// `None` for a Space this engine does not know.
    pub fn known_space_ordinal(&self, space: SpaceId) -> Option<(usize, usize)> {
        let index = self.spaces.keys().position(|known| *known == space)?;
        Some((index + 1, self.spaces.len()))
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
    /// fact selects one again. Fixtures only; production selects the current
    /// Space through [`Self::switch_space`] behind confirmed Space facts.
    pub fn clear_current_space(&mut self) {
        self.current_space = None;
    }

    pub fn current_view(&self) -> Option<KnownSpaceView<'_>> {
        self.view(self.current_space?)
    }

    pub fn view(&self, space: SpaceId) -> Option<KnownSpaceView<'_>> {
        self.spaces
            .get(&space)
            .map(|state| KnownSpaceView::new(state, &self.config))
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

    /// Mutable Layout Memory for one Known Space, or for the current one when
    /// `space` is `None`. The caller owns what it records: the daemon stamps
    /// bounded exemptions from a pass it just ran, which no read-only view can
    /// express.
    pub fn layout_memory_mut_for_space(
        &mut self,
        space: Option<SpaceId>,
    ) -> Option<&mut LayoutMemory> {
        match space {
            Some(space) => self
                .spaces
                .get_mut(&space)
                .map(|state| &mut state.layout_memory),
            None => self
                .current_state_mut()
                .map(|state| &mut state.layout_memory),
        }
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

    pub(super) fn assign_first_seen(&mut self, window_id: WindowId) -> u64 {
        if let Some(sequence) = self.first_seen.get(&window_id) {
            return *sequence;
        }
        let sequence = self.next_first_seen_seq;
        self.next_first_seen_seq += 1;
        self.first_seen.insert(window_id, sequence);
        sequence
    }

    pub(super) fn current_state(&self) -> Option<&KnownSpaceState> {
        self.spaces.get(&self.current_space?)
    }

    pub(super) fn current_state_mut(&mut self) -> Option<&mut KnownSpaceState> {
        let space = self.current_space?;
        self.spaces.get_mut(&space)
    }
}
