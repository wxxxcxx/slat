//! Pure dual-entry window-management state machine (`CoreMachine`).
//!
//! No IO, no clock, no retries, no pixel tracking, no `WindowLimits`, and no
//! platform failure enums may enter this module (ADR-0048).

use super::layout::{CoreLayoutParams, compute_slot_rects};
use super::{
    CommandKind, CommandOutcome, CommandRejection, CoreCommand, CoreEvent, DisplayTopology, Effect,
    WindowFacts,
};
use crate::{
    CoreFloatingLayer, DisplayId, LogicalWindowId, ProcessId, Rect, RuleDecision,
    RuleDecisionLedger, RuleSet, SlotProfile, SpaceId, WindowChain, WindowChainEntry, WindowClass,
};
use std::collections::{BTreeMap, BTreeSet};

/// Per-Space pure tiling truth held by [`CoreMachine`].
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct SpaceTilingState {
    pub(super) chain: WindowChain,
    pub(super) profile: SlotProfile,
    pub(super) reset_snapshot: Option<SlotProfile>,
    pub(super) floating: CoreFloatingLayer,
    pub(super) user_floating: BTreeSet<LogicalWindowId>,
    pub(super) mru: Vec<LogicalWindowId>,
}

/// Pure window-management state machine exposing the semantic dual-entry
/// protocol (`handle_event` and `handle_command`).
#[derive(Debug, Clone, PartialEq)]
pub struct CoreMachine {
    tiling_enabled: bool,
    pub(super) layout_params: CoreLayoutParams,
    pub(super) rules: RuleSet,
    pub(super) rule_decisions: RuleDecisionLedger,
    pub(super) rule_class_overrides: BTreeMap<LogicalWindowId, WindowClass>,
    pub(super) first_window_by_pid: BTreeMap<ProcessId, LogicalWindowId>,
    pub(super) displays: Vec<DisplayTopology>,
    pub(super) active_display: Option<DisplayId>,
    visible_spaces: Vec<SpaceId>,
    pub(super) active_space: Option<SpaceId>,
    pub(super) windows: BTreeMap<LogicalWindowId, WindowFacts>,
    pub(super) spaces: BTreeMap<SpaceId, SpaceTilingState>,
    pub(super) next_first_seen_seq: u64,
}

impl Default for CoreMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl CoreMachine {
    /// Create a fresh core state machine with default layout parameters and
    /// tiling enabled.
    pub fn new() -> Self {
        Self::with_layout_params(CoreLayoutParams::default())
    }

    /// Create a fresh core state machine with explicit layout parameters.
    pub fn with_layout_params(layout_params: CoreLayoutParams) -> Self {
        Self {
            tiling_enabled: true,
            layout_params,
            rules: RuleSet::empty(),
            rule_decisions: RuleDecisionLedger::new(),
            rule_class_overrides: BTreeMap::new(),
            first_window_by_pid: BTreeMap::new(),
            displays: Vec::new(),
            active_display: None,
            visible_spaces: Vec::new(),
            active_space: None,
            windows: BTreeMap::new(),
            spaces: BTreeMap::new(),
            next_first_seen_seq: 1,
        }
    }

    pub fn with_rules(mut self, rules: RuleSet) -> Self {
        self.rules = rules;
        self
    }

    pub fn set_rules(&mut self, rules: RuleSet) {
        self.rules = rules;
    }

    pub fn rules(&self) -> &RuleSet {
        &self.rules
    }

    pub fn floating_layer(&self, space: SpaceId) -> Option<&CoreFloatingLayer> {
        self.spaces.get(&space).map(|state| &state.floating)
    }

    pub fn is_user_floating(&self, space: SpaceId, id: LogicalWindowId) -> bool {
        self.spaces
            .get(&space)
            .is_some_and(|state| state.user_floating.contains(&id))
    }

    pub fn rule_decision(&self, id: LogicalWindowId) -> Option<&RuleDecision> {
        self.rule_decisions.get(id)
    }

    pub fn rule_class_override(&self, id: LogicalWindowId) -> Option<WindowClass> {
        self.rule_class_overrides.get(&id).copied()
    }

    pub const fn is_tiling_enabled(&self) -> bool {
        self.tiling_enabled
    }

    pub fn layout_params(&self) -> &CoreLayoutParams {
        &self.layout_params
    }

    pub fn active_space(&self) -> Option<SpaceId> {
        self.active_space
    }

    pub fn active_display(&self) -> Option<&DisplayId> {
        self.active_display.as_ref()
    }

    pub fn visible_spaces(&self) -> &[SpaceId] {
        &self.visible_spaces
    }

    pub fn displays(&self) -> &[DisplayTopology] {
        &self.displays
    }

    pub fn window_facts(&self, id: LogicalWindowId) -> Option<&WindowFacts> {
        self.windows.get(&id)
    }

    pub fn window_chain(&self, space: SpaceId) -> Option<&WindowChain> {
        self.spaces.get(&space).map(|state| &state.chain)
    }

    pub fn slot_profile(&self, space: SpaceId) -> Option<&SlotProfile> {
        self.spaces.get(&space).map(|state| &state.profile)
    }

    pub fn mru_history(&self, space: SpaceId) -> Option<&[LogicalWindowId]> {
        self.spaces.get(&space).map(|state| state.mru.as_slice())
    }

    /// Asynchronous system-fact entry point.
    ///
    /// Consumes a platform-guaranteed [`CoreEvent`] and returns declarative
    /// [`Effect`]s without IO, clocks, or error enums.
    pub fn handle_event(&mut self, event: CoreEvent) -> Vec<Effect> {
        match event {
            CoreEvent::WindowAppeared { facts } => self.on_window_appeared(facts),
            CoreEvent::WindowFactsChanged { facts } => self.on_window_facts_changed(facts),
            CoreEvent::WindowClosed { id } => self.on_window_closed(id),
            CoreEvent::FocusChanged { focused } => {
                self.on_focus_changed(focused);
                Vec::new()
            }
            CoreEvent::TopologyChanged {
                displays,
                active_display,
            } => self.on_topology_changed(displays, active_display),
            CoreEvent::VisibleSpacesChanged {
                visible_spaces,
                active_space,
            } => self.on_visible_spaces_changed(visible_spaces, active_space),
        }
    }

    /// Synchronous command entry point for hotkeys, gesture convergence, and
    /// IPC/CLI commands.
    ///
    /// Returns a structured [`CommandOutcome`] alongside any emitted
    /// [`Effect`]s. Commands requiring a focused window fail closed when
    /// `command.focus.window` is `None`.
    pub fn handle_command(&mut self, command: CoreCommand) -> (CommandOutcome, Vec<Effect>) {
        if matches!(command.kind, CommandKind::ToggleTiling) {
            self.tiling_enabled = !self.tiling_enabled;
            let effects = if self.tiling_enabled {
                self.active_space
                    .map(|space| self.layout_effects_for_space(space))
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            return (CommandOutcome::Applied { changed: true }, effects);
        }

        if !self.tiling_enabled && command.kind.requires_tiling_enabled() {
            return (
                CommandOutcome::Rejected(CommandRejection::Disabled),
                Vec::new(),
            );
        }

        if command.kind.requires_focused_window() && command.focus.window.is_none() {
            return (
                CommandOutcome::Rejected(CommandRejection::NoFocusedWindow),
                Vec::new(),
            );
        }

        match command.kind {
            CommandKind::Swap(direction) => self.cmd_swap(direction, command.focus.window),
            CommandKind::SwapSlots { slot_a, slot_b } => self.cmd_swap_slots(slot_a, slot_b),
            CommandKind::AdjustLayoutRatio(action) => {
                self.cmd_adjust_layout_ratio(action, command.focus.window)
            }
            CommandKind::SetSlotProfileRatio { slot, ratio } => {
                self.cmd_set_slot_profile_ratio(slot, ratio)
            }
            CommandKind::ResetSlotProfile => self.cmd_reset_slot_profile(),
            CommandKind::UndoSlotProfileReset => self.cmd_undo_slot_profile_reset(),
            CommandKind::Focus(focus_command) => self.cmd_focus(focus_command, &command.focus),
            CommandKind::FocusDisplay(target) => self.cmd_focus_display(&target, &command.focus),
            CommandKind::ToggleFloating => self.cmd_toggle_floating(command.focus.window),
            _ => (
                CommandOutcome::Rejected(CommandRejection::NotImplemented),
                Vec::new(),
            ),
        }
    }

    fn on_window_appeared(&mut self, facts: WindowFacts) -> Vec<Effect> {
        if self.windows.get(&facts.id) == Some(&facts) {
            return Vec::new();
        }
        let id = facts.id;
        self.windows.insert(id, facts.clone());
        self.classify_appeared_window(&facts)
    }

    fn on_window_facts_changed(&mut self, facts: WindowFacts) -> Vec<Effect> {
        if self.windows.get(&facts.id) == Some(&facts) {
            return Vec::new();
        }
        let id = facts.id;
        let new_space = facts.space;
        let old_space = self
            .windows
            .insert(id, facts.clone())
            .map(|prev| prev.space);

        let mut affected_spaces = Vec::new();
        if let Some(prev_space) = old_space
            && prev_space != new_space
        {
            if let Some(prev_state) = self.spaces.get_mut(&prev_space) {
                prev_state.mru.retain(|existing| *existing != id);
                prev_state.floating.remove(id);
                prev_state.user_floating.remove(&id);
            }
            if self.remove_from_chain(prev_space, id) {
                affected_spaces.push(prev_space);
            }
        }

        let class = self.effective_window_class(new_space, &facts);
        match class {
            WindowClass::Tiled => {
                if let Some(state) = self.spaces.get_mut(&new_space) {
                    state.floating.remove(id);
                }
                self.add_to_chain(new_space, id);
                affected_spaces.push(new_space);
            }
            WindowClass::Floating => {
                if self.remove_from_chain(new_space, id) {
                    affected_spaces.push(new_space);
                }
                let state = self.spaces.entry(new_space).or_default();
                if !state.floating.contains(id) {
                    state.floating.add(id);
                }
            }
            WindowClass::Ignored => {
                if self.remove_from_chain(new_space, id) {
                    affected_spaces.push(new_space);
                }
                if let Some(state) = self.spaces.get_mut(&new_space) {
                    state.floating.remove(id);
                }
            }
        }

        let mut effects = Vec::new();
        for space in affected_spaces {
            effects.extend(self.layout_effects_for_space(space));
        }
        effects
    }

    fn on_window_closed(&mut self, id: LogicalWindowId) -> Vec<Effect> {
        let Some(removed) = self.windows.remove(&id) else {
            return Vec::new();
        };
        self.rule_decisions.remove(id);
        self.rule_class_overrides.remove(&id);
        if let Some(state) = self.spaces.get_mut(&removed.space) {
            state.mru.retain(|existing| *existing != id);
            state.floating.remove(id);
            state.user_floating.remove(&id);
        }
        if self.remove_from_chain(removed.space, id) {
            return self.layout_effects_for_space(removed.space);
        }
        Vec::new()
    }

    fn on_focus_changed(&mut self, focused: Option<LogicalWindowId>) {
        let Some(id) = focused else {
            return;
        };
        let Some(space) = self.windows.get(&id).map(|facts| facts.space) else {
            return;
        };
        if let Some(state) = self.spaces.get_mut(&space)
            && state.floating.contains(id)
        {
            state.floating.touch_recency(id);
        }
        self.touch_mru(space, id);
    }

    fn on_topology_changed(
        &mut self,
        displays: Vec<DisplayTopology>,
        active_display: Option<DisplayId>,
    ) -> Vec<Effect> {
        if self.displays == displays && self.active_display == active_display {
            return Vec::new();
        }
        self.displays = displays;
        self.active_display = active_display;
        if self.active_space.is_none() {
            self.active_space = self.derive_active_space();
        }
        self.active_space
            .map(|space| self.layout_effects_for_space(space))
            .unwrap_or_default()
    }

    fn on_visible_spaces_changed(
        &mut self,
        visible_spaces: Vec<SpaceId>,
        active_space: Option<SpaceId>,
    ) -> Vec<Effect> {
        if self.visible_spaces == visible_spaces && self.active_space == active_space {
            return Vec::new();
        }
        self.visible_spaces = visible_spaces;
        self.active_space = active_space;
        self.active_space
            .map(|space| self.layout_effects_for_space(space))
            .unwrap_or_default()
    }

    pub(super) fn add_to_chain(&mut self, space: SpaceId, id: LogicalWindowId) {
        let seq = self.next_first_seen_seq;
        let state = self.spaces.entry(space).or_default();
        if !state.chain.contains(id) {
            self.next_first_seen_seq += 1;
            state.chain.append_discovered(vec![WindowChainEntry {
                window_id: id,
                first_seen_seq: seq,
            }]);
            state
                .profile
                .ensure_len(state.chain.len().saturating_sub(1));
        }
    }

    pub(super) fn remove_from_chain(&mut self, space: SpaceId, id: LogicalWindowId) -> bool {
        self.spaces
            .get_mut(&space)
            .and_then(|state| state.chain.remove(id))
            .is_some()
    }

    pub(super) fn layout_effects_for_space(&self, space: SpaceId) -> Vec<Effect> {
        if !self.tiling_enabled {
            return Vec::new();
        }
        let Some(visible_frame) = self.visible_frame_for_space(space) else {
            return Vec::new();
        };
        let Some(state) = self.spaces.get(&space) else {
            return Vec::new();
        };
        compute_slot_rects(
            &state.chain,
            &state.profile,
            visible_frame,
            &self.layout_params,
        )
        .into_iter()
        .map(|(id, frame)| Effect::Place { id, frame })
        .collect()
    }

    pub(super) fn visible_frame_for_space(&self, space: SpaceId) -> Option<Rect> {
        let showing_active = self.displays.iter().find(|display| {
            display.current_space == Some(space)
                && self.active_display.as_ref() == Some(&display.id)
        });
        if let Some(display) = showing_active {
            return Some(display.visible_frame);
        }
        if let Some(display) = self
            .displays
            .iter()
            .find(|display| display.current_space == Some(space))
        {
            return Some(display.visible_frame);
        }
        self.displays
            .iter()
            .find(|display| display.spaces.iter().any(|info| info.id == space))
            .map(|display| display.visible_frame)
    }

    fn derive_active_space(&self) -> Option<SpaceId> {
        if let Some(active_id) = self.active_display.as_ref()
            && let Some(space) = self
                .displays
                .iter()
                .find(|display| &display.id == active_id)
                .and_then(|display| display.current_space)
        {
            return Some(space);
        }
        self.displays
            .iter()
            .find_map(|display| display.current_space)
    }
}
