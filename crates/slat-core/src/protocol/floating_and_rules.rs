//! Pure floating-layer classification, `ToggleFloating`, and window-rule
//! evaluation for [`CoreMachine`].

use super::{CommandOutcome, CommandRejection, CoreMachine, Effect, WindowFacts};
use crate::{
    DisplayId, LogicalWindowId, RuleAction, RuleApplication, RuleDecision, RuleEvaluation,
    RuleFacts, RuleRef, RuleSpaceTarget, SpaceId, WindowChain, WindowChainEntry, WindowClass,
};

impl CoreMachine {
    pub(super) fn classify_appeared_window(&mut self, facts: &WindowFacts) -> Vec<Effect> {
        let id = facts.id;
        let space = facts.space;
        let first_window_of_app = *self.first_window_by_pid.entry(facts.pid).or_insert(id) == id;

        let mut extra_effects = Vec::new();
        let mut target_space = space;
        let mut requested_slot: Option<usize> = None;

        if self.rules.enabled && !self.rule_decisions.contains(id) {
            let rule_facts = RuleFacts::from_window_facts(facts, first_window_of_app);
            match self.rules.evaluate(&rule_facts) {
                RuleEvaluation::Matched {
                    index,
                    name,
                    action,
                } => {
                    let rule_ref = RuleRef {
                        index,
                        name,
                        action,
                    };
                    if let Some(class) = RuleFacts::action_override(action) {
                        self.rule_class_overrides.insert(id, class);
                    }
                    match action {
                        RuleAction::Floating | RuleAction::Ignore => {
                            self.rule_decisions.insert(
                                id,
                                RuleDecision::Matched {
                                    rule: rule_ref,
                                    application: RuleApplication::Applied,
                                    detail: None,
                                },
                            );
                        }
                        RuleAction::Slot { index: slot } => {
                            requested_slot = Some(slot.get().saturating_sub(1));
                            self.rule_decisions.insert(
                                id,
                                RuleDecision::Matched {
                                    rule: rule_ref,
                                    application: RuleApplication::Applied,
                                    detail: None,
                                },
                            );
                        }
                        RuleAction::Space { target, follow, .. } => {
                            if let Some(dest) = self.apply_rule_space_move(
                                id,
                                space,
                                target,
                                follow,
                                rule_ref,
                                &mut extra_effects,
                            ) {
                                target_space = dest;
                            }
                        }
                        RuleAction::SpaceAtSlot {
                            target,
                            slot,
                            follow,
                        } => {
                            if let Some(dest) = self.apply_rule_space_move(
                                id,
                                space,
                                target,
                                follow,
                                rule_ref,
                                &mut extra_effects,
                            ) {
                                target_space = dest;
                                requested_slot = Some(slot.get().saturating_sub(1));
                            }
                        }
                    }
                }
                RuleEvaluation::NoMatch => {
                    self.rule_decisions.insert(id, RuleDecision::NoMatch);
                }
                RuleEvaluation::Unresolved => {}
            }
        }

        let class = self.effective_window_class(target_space, facts);
        match class {
            WindowClass::Ignored => extra_effects,
            WindowClass::Floating => {
                let state = self.spaces.entry(target_space).or_default();
                state.floating.add(id);
                let mut effects = extra_effects;
                effects.push(Effect::Raise { id });
                effects
            }
            WindowClass::Tiled => {
                // A new standard tiled window joining a maximizing Space exits
                // Maximize so the new window is laid out alongside the chain.
                if let Some(state) = self.spaces.get_mut(&target_space) {
                    state.maximized = None;
                }
                if let Some(slot_index) = requested_slot {
                    self.insert_into_chain_at(target_space, id, slot_index);
                } else {
                    self.add_to_chain(target_space, id);
                }
                let mut effects = self.layout_effects_for_space(target_space);
                effects.extend(extra_effects);
                effects
            }
        }
    }

    pub(super) fn effective_window_class(
        &self,
        space: SpaceId,
        facts: &WindowFacts,
    ) -> WindowClass {
        if let Some(override_class) = self.rule_class_overrides.get(&facts.id).copied() {
            return override_class;
        }
        if !facts.is_manageable() {
            return WindowClass::Ignored;
        }
        if self
            .spaces
            .get(&space)
            .is_some_and(|state| state.user_floating.contains(&facts.id))
        {
            return WindowClass::Floating;
        }
        if facts.is_tiling_eligible() {
            WindowClass::Tiled
        } else {
            WindowClass::Floating
        }
    }

    pub(super) fn cmd_toggle_floating(
        &mut self,
        focused: Option<LogicalWindowId>,
    ) -> (CommandOutcome, Vec<Effect>) {
        let Some(space) = self.active_space else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoActiveSpace),
                Vec::new(),
            );
        };
        let Some(window_id) = focused else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoFocusedWindow),
                Vec::new(),
            );
        };

        let in_floating = self
            .spaces
            .get(&space)
            .is_some_and(|state| state.floating.contains(window_id));
        if in_floating {
            self.rule_class_overrides.remove(&window_id);
            self.rule_decisions.mark_user_overridden(window_id);
            if let Some(state) = self.spaces.get_mut(&space) {
                state.floating.remove(window_id);
                state.user_floating.remove(&window_id);
            }
            self.add_to_chain(space, window_id);
            self.touch_mru(space, window_id);
            let mut effects = self.layout_effects_for_space(space);
            effects.extend(self.focus_effects_for_window(space, window_id));
            return (CommandOutcome::Applied { changed: true }, effects);
        }

        let in_chain = self
            .spaces
            .get(&space)
            .is_some_and(|state| state.chain.contains(window_id));
        if in_chain {
            let _ = self.remove_from_chain(space, window_id);
            let mut effects = self.layout_effects_for_space(space);
            effects.extend(self.move_window_to_user_floating(space, window_id));
            return (CommandOutcome::Applied { changed: true }, effects);
        }

        // Adopt a window that a rule marked `ignore` into the Floating Layer.
        if self.rule_class_overrides.get(&window_id) == Some(&WindowClass::Ignored) {
            let effects = self.move_window_to_user_floating(space, window_id);
            return (CommandOutcome::Applied { changed: true }, effects);
        }

        (
            CommandOutcome::Rejected(CommandRejection::NoFocusedWindow),
            Vec::new(),
        )
    }

    fn move_window_to_user_floating(
        &mut self,
        space: SpaceId,
        window_id: LogicalWindowId,
    ) -> Vec<Effect> {
        self.rule_class_overrides.remove(&window_id);
        self.rule_decisions.mark_user_overridden(window_id);
        let state = self.spaces.entry(space).or_default();
        state.floating.add(window_id);
        state.user_floating.insert(window_id);
        let raise_order: Vec<LogicalWindowId> = state.floating.raise_sequence().to_vec();
        self.touch_mru(space, window_id);
        let mut effects = Vec::with_capacity(raise_order.len() + 1);
        for floating_id in raise_order {
            effects.push(Effect::Raise { id: floating_id });
        }
        effects.push(Effect::Focus { id: window_id });
        effects
    }

    fn apply_rule_space_move(
        &mut self,
        id: LogicalWindowId,
        source_space: SpaceId,
        target: RuleSpaceTarget,
        follow: bool,
        rule_ref: RuleRef,
        extra_effects: &mut Vec<Effect>,
    ) -> Option<SpaceId> {
        let Some((dest_space, dest_display)) = self.resolve_rule_space(source_space, target) else {
            self.rule_class_overrides.remove(&id);
            self.rule_decisions.insert(
                id,
                RuleDecision::Matched {
                    rule: rule_ref,
                    application: RuleApplication::Failed,
                    detail: Some("target Space does not exist".into()),
                },
            );
            return None;
        };
        if let Some(stored) = self.windows.get_mut(&id) {
            stored.space = dest_space;
        }
        extra_effects.push(Effect::MoveToSpace {
            id,
            space: dest_space,
        });
        if follow {
            extra_effects.push(Effect::SwitchSpace {
                display: dest_display,
                target: dest_space,
            });
        }
        self.rule_decisions.insert(
            id,
            RuleDecision::Matched {
                rule: rule_ref,
                application: RuleApplication::Applied,
                detail: None,
            },
        );
        Some(dest_space)
    }

    fn insert_into_chain_at(&mut self, space: SpaceId, id: LogicalWindowId, slot_index: usize) {
        let seq = self.next_first_seen_seq;
        let state = self.spaces.entry(space).or_default();
        if state.chain.contains(id) {
            return;
        }
        self.next_first_seen_seq += 1;
        let mut entries = state.chain.entries().to_vec();
        let insert_at = slot_index.min(entries.len());
        entries.insert(
            insert_at,
            WindowChainEntry {
                window_id: id,
                first_seen_seq: seq,
            },
        );
        state.chain = WindowChain::from_entries(entries);
        state
            .profile
            .ensure_len(state.chain.len().saturating_sub(1));
    }

    fn resolve_rule_space(
        &self,
        source_space: SpaceId,
        target: RuleSpaceTarget,
    ) -> Option<(SpaceId, DisplayId)> {
        match target {
            RuleSpaceTarget::Id(space_id) => self
                .displays
                .iter()
                .find(|display| display.spaces.iter().any(|s| s.id == space_id))
                .map(|display| (space_id, display.id.clone())),
            RuleSpaceTarget::Index(index) => {
                let owner = self
                    .displays
                    .iter()
                    .find(|display| display.spaces.iter().any(|s| s.id == source_space))
                    .or_else(|| {
                        self.active_display
                            .as_ref()
                            .and_then(|id| self.displays.iter().find(|display| &display.id == id))
                    })
                    .or_else(|| self.displays.first())?;
                let zero_based = index.checked_sub(1)?;
                let target_space = owner.spaces.get(zero_based)?.id;
                Some((target_space, owner.id.clone()))
            }
        }
    }
}
