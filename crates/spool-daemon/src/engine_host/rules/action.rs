use super::*;
use crate::identity_bridge::{legacy_logical_to_surface, legacy_surface_to_logical};

/// Why a rule's Space target has no answer yet.
#[derive(Debug)]
pub(in crate::engine_host) enum RuleTargetError {
    /// A fact is missing; the action stays `Deferred` and is retried.
    Deferred(String),
    /// The target cannot exist; the action is terminally `Failed`.
    Failed(String),
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(in crate::engine_host) fn retry_deferred_rule_action(
        &mut self,
        window_id: WindowId,
        decision: &RuleDecision,
        live: &spool_domain::LiveWindow,
    ) {
        let RuleDecision::Matched {
            rule,
            application: RuleApplication::Deferred,
            ..
        } = decision
        else {
            return;
        };
        if !live.is_layout_writable() {
            return;
        }
        if rule.action.is_move() {
            // The post-classification pass owns move actions. A
            // `space` + `floating` action still owes the class override the
            // classifier reads; `apply_rule_action` did not run on the pass
            // that only recorded Deferred.
            self.apply_action_class_override(window_id, rule.action);
            self.rule_ledgers
                .decisions
                .mark_pending(legacy_surface_to_logical(window_id), None);
        }
    }

    /// Record the class a move action owes the classifier, if any.
    fn apply_action_class_override(&mut self, window_id: WindowId, action: RuleAction) {
        if let Some(class) = RuleFacts::action_override(action) {
            self.spaces
                .set_rule_class_override(legacy_surface_to_logical(window_id), class);
        }
    }

    /// Apply a matched action atomically.
    ///
    /// `floating`/`ignore` are class overrides the classifier reads before its
    /// own facts, so they land immediately. A `space`/`slot` action needs the
    /// container identity classification establishes: it is recorded as
    /// `Pending` and dispatched by [`Self::apply_pending_rule_actions`] after
    /// the pass has adopted every Visible Space (spec §动作的应用路径).
    pub(in crate::engine_host) fn apply_rule_action(
        &mut self,
        window_id: WindowId,
        rule: RuleRef,
        visible_space: Option<SpaceId>,
    ) {
        self.apply_action_class_override(window_id, rule.action);
        if rule.action.is_move() {
            // The Visible Space the rule was decided in is the origin every
            // later tick compares against: a user move during Deferred must
            // win, while a Space transition's leaving Space must not.
            self.remember_rule_move_origin(window_id, visible_space);
            self.rule_ledgers.decisions.insert(
                legacy_surface_to_logical(window_id),
                RuleDecision::Matched {
                    rule,
                    application: RuleApplication::Pending,
                    detail: None,
                },
            );
            return;
        }
        self.rule_ledgers.decisions.insert(
            legacy_surface_to_logical(window_id),
            RuleDecision::Matched {
                rule: rule.clone(),
                application: RuleApplication::Applied,
                detail: None,
            },
        );
        self.report_rule_decision(window_id, &rule, RuleApplication::Applied, None);
    }

    /// Remember where a move action started, before it may be dispatched.
    ///
    /// A Deferred action can wait across many ticks. Recording the window's
    /// live Space and engine container here is what lets the eventual apply
    /// notice that the user moved the window in the meantime (ADR-0032).
    pub(in crate::engine_host) fn remember_rule_move_origin(
        &mut self,
        window_id: WindowId,
        visible_space: Option<SpaceId>,
    ) {
        if self
            .rule_ledgers
            .move_attempt(window_id)
            .is_some_and(|attempt| attempt.source_space.is_some())
        {
            return;
        }
        let container = self
            .spaces
            .window_container_id(legacy_surface_to_logical(window_id))
            .map(|(_, container)| container);
        let attempt = self.rule_ledgers.open_move_attempt(window_id);
        if attempt.source_space.is_none() {
            attempt.source_space = visible_space;
        }
        if attempt.container.is_none() {
            attempt.container = container;
        }
    }

    /// Whether a deferred window's live membership already names the Space the
    /// rule wants.
    ///
    /// A minimized window becomes writable again without this rule writing
    /// anything. The app (or the WindowServer) may restore it straight into a
    /// different Space, including the rule's own target. That is the action
    /// succeeding without a dispatch, not a user move: the origin check would
    /// otherwise mark the Decision `UserOverridden` even though the window sits
    /// exactly where the rule asked it to go.
    pub(in crate::engine_host) fn deferred_live_space_is_rule_target(
        &self,
        rule: &RuleRef,
        displays: &[DisplayInfo],
        origin: SpaceId,
        live_spaces: &[SpaceId],
    ) -> bool {
        let Some(target) = rule.action.space_target() else {
            return false;
        };
        // Resolve the index on the display the rule was decided on, not on
        // wherever the window sits now: a user drag to another display must not
        // turn that display's matching ordinal into the rule's target.
        let Some(window_display) = spool_domain::owner_display(displays, origin) else {
            return false;
        };
        matches!(
            self.resolve_rule_space_target(target, window_display, displays),
            Ok((target_space, _)) if live_spaces.contains(&target_space)
        )
    }

    /// Record `Deferred` without repeating the same diagnostic every pass.
    pub(in crate::engine_host) fn defer_rule_action(
        &mut self,
        window_id: WindowId,
        rule: &RuleRef,
        detail: &str,
    ) {
        let already_deferred = matches!(
            self.rule_ledgers.decisions.get(legacy_surface_to_logical(window_id)),
            Some(RuleDecision::Matched {
                application: RuleApplication::Deferred,
                detail: Some(current),
                ..
            }) if current == detail
        );
        self.rule_ledgers.decisions.insert(
            legacy_surface_to_logical(window_id),
            RuleDecision::Matched {
                rule: rule.clone(),
                application: RuleApplication::Deferred,
                detail: Some(detail.to_owned()),
            },
        );
        if !already_deferred {
            self.report_rule_decision(window_id, rule, RuleApplication::Deferred, Some(detail));
        }
    }

    /// Terminal failure: the window stays where it is and the reason is the
    /// decision's readable diagnostic (ADR-0032/ADR-0033). A `space` +
    /// `floating` action also rolls its class override back: an action applies
    /// as a whole, never partially.
    pub(in crate::engine_host) fn fail_rule_action(
        &mut self,
        window_id: WindowId,
        rule: &RuleRef,
        detail: &str,
    ) {
        if RuleFacts::action_override(rule.action).is_some() {
            self.spaces
                .clear_rule_class_override(legacy_surface_to_logical(window_id));
        }
        self.rule_ledgers
            .decisions
            .mark_failed(legacy_surface_to_logical(window_id), detail);
        self.rule_ledgers.take_move_attempt(window_id);
        self.report_rule_decision(window_id, rule, RuleApplication::Failed, Some(detail));
    }

    /// The user acted first: drop the action and any class override it wrote
    /// (ADR-0032).
    pub(in crate::engine_host) fn abandon_rule_action(
        &mut self,
        window_id: WindowId,
        rule: &RuleRef,
    ) {
        if RuleFacts::action_override(rule.action).is_some() {
            self.spaces
                .clear_rule_class_override(legacy_surface_to_logical(window_id));
        }
        self.rule_ledgers
            .decisions
            .mark_user_overridden(legacy_surface_to_logical(window_id));
        self.rule_ledgers.take_move_attempt(window_id);
    }

    /// Dispatch every matched move action after classification.
    ///
    /// A move never commits on the platform write alone: the live Space
    /// membership has to confirm it first (ADR-0013). Every tick that makes no
    /// progress spends one bounded attempt — including an unreadable window,
    /// a missing container identity and an unresolvable display — so a
    /// decision can never wait forever (Q9).
    pub(in crate::engine_host) fn apply_pending_rule_actions(
        &mut self,
        displays: &[DisplayInfo],
        apply_layout: bool,
    ) {
        let pending = self
            .rule_ledgers
            .decisions
            .iter()
            .filter_map(|(window_id, decision)| match decision {
                RuleDecision::Matched {
                    rule,
                    application: RuleApplication::Pending | RuleApplication::Deferred,
                    ..
                } if rule.action.is_move() => Some((*window_id, rule.clone())),
                _ => None,
            })
            .collect::<Vec<_>>();
        if pending.is_empty() {
            return;
        }

        let mut moved_displays: Vec<DisplayInfo> = Vec::new();
        for (window_id, rule) in pending {
            if let Some(display) =
                self.apply_pending_rule_move(legacy_logical_to_surface(window_id), &rule, displays)
                && !moved_displays.iter().any(|known| known.id == display.id)
            {
                moved_displays.push(display);
            }
        }
        if !apply_layout {
            return;
        }
        for display in moved_displays {
            self.apply_layout_for(&display, spool_domain::PassOrigin::Background);
        }
    }

    /// `follow = true`: after the move is confirmed, switch the display to the
    /// target Space through the system transition (ADR-0033) and, on failure,
    /// restore the source Space exactly like the container-move command.
    pub(in crate::engine_host) fn follow_rule_move(
        &mut self,
        window_id: WindowId,
        source_space: SpaceId,
        source_display: &DisplayInfo,
        target_space: SpaceId,
        target_display: &DisplayInfo,
    ) -> bool {
        if self
            .switch_display_to_space(target_space, target_display)
            .is_err()
        {
            self.scheduler
                .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
            return false;
        }
        self.apply_layout_for(target_display, spool_domain::PassOrigin::Background);
        self.refresh_visible_split_handles();
        self.retain_managed_standins();
        self.sync_standin_visibility_from_current_displays();
        if !self.verify_window_in_confirmed_space(
            window_id,
            target_space,
            "followed rule move refused",
        ) {
            self.restore_follow_source(source_space, source_display);
            return false;
        }
        true
    }

    /// Switch a display to `target_space` and adopt the new Space. The single
    /// implementation behind Space commands, container follow and rule follow.
    ///
    /// On `Superseded` the gesture was posted — its steps chained from the
    /// previous in-flight target, or from the live current when there was
    /// none — but the readback was cut short by a newer request: record this
    /// switch's target as the new in-flight origin for the superseding
    /// switch, and touch no state (the transition is unconfirmed; the final
    /// switch of the chain applies engine state, layout and activation for
    /// its own target).
    pub(in crate::engine_host) fn switch_display_to_space(
        &mut self,
        target_space: SpaceId,
        display: &DisplayInfo,
    ) -> Result<(), SpaceSwitchOutcome> {
        let origin = self.space_switch.in_flight_switch_target.take();
        match self.desktop.switch_space(
            target_space,
            &display.id,
            self.space_switch.animation,
            self.space_switch.stretch_duration_ms,
            origin,
        ) {
            SpaceSwitchOutcome::Switched | SpaceSwitchOutcome::Noop => {
                self.spaces.ensure_space(target_space);
                self.spaces.switch_space(target_space);
                self.focus_guard.focus_display_id = Some(display.id.clone());
                let inventory = self.inventory_after_space_activation(target_space, display);
                if !self.adopt_space_if_needed(target_space, display, &inventory) {
                    self.defer_reconcile_retry();
                }
                Ok(())
            }
            SpaceSwitchOutcome::Superseded => {
                self.space_switch.in_flight_switch_target = Some(target_space);
                Err(SpaceSwitchOutcome::Superseded)
            }
            outcome @ (SpaceSwitchOutcome::Unsupported | SpaceSwitchOutcome::Failed) => {
                self.report_space_switch_failure(target_space, &display.id, outcome);
                Err(outcome)
            }
        }
    }

    /// The display that owns the window, in the order spec Q3 names: the
    /// window's live Spaces (the multi-display Owner Display seam), then the
    /// engine Space it is classified into, then the focus display.
    pub(in crate::engine_host) fn rule_window_display(
        &self,
        displays: &[DisplayInfo],
        window_id: WindowId,
        engine_space: SpaceId,
    ) -> Option<DisplayInfo> {
        let live_spaces = self
            .desktop
            .spaces_of_window(window_id)
            .ok()
            .flatten()
            .filter(|spaces| !spaces.is_empty());
        self.rule_owner_display(displays, live_spaces.as_deref(), Some(engine_space))
    }

    /// The display that owns a window, in spec Q3 order: its live Spaces (the
    /// multi-display Owner Display seam), the engine Space it is classified
    /// into, then the focus display. One chain for rule moves, explain and
    /// undo.
    pub(in crate::engine_host) fn rule_owner_display(
        &self,
        displays: &[DisplayInfo],
        live_spaces: Option<&[SpaceId]>,
        engine_space: Option<SpaceId>,
    ) -> Option<DisplayInfo> {
        live_spaces
            .and_then(|spaces| spool_domain::owner_display_for_any(displays, spaces).cloned())
            .or_else(|| {
                engine_space
                    .and_then(|space| spool_domain::owner_display(displays, space))
                    .cloned()
            })
            .or_else(|| self.focus_display(displays))
    }

    /// Resolve a rule's `space` target (Q3).
    ///
    /// `id` exists when a readable display inventory lists it; an inventory
    /// that could not be read is `Deferred`, never "does not exist"
    /// (ADR-0032). `index` is the window's Owner Display's own ordinal.
    pub(in crate::engine_host) fn resolve_rule_space_target(
        &self,
        target: spool_domain::RuleSpaceTarget,
        window_display: &DisplayInfo,
        displays: &[DisplayInfo],
    ) -> Result<(SpaceId, DisplayInfo), RuleTargetError> {
        match target {
            spool_domain::RuleSpaceTarget::Id(space) => {
                // Mirrors `resolve_space_target`'s Id branch; it cannot reuse
                // it verbatim because only the rule path must tell an
                // unreadable inventory (Deferred) from a readable absence
                // (Failed).
                if let Some(display) = spool_domain::owner_display(displays, space) {
                    return Ok((space, display.clone()));
                }
                if displays.is_empty() || displays.iter().any(|display| display.spaces.is_none()) {
                    return Err(RuleTargetError::Deferred(format!(
                        "the Space inventory that could name #{} is unreadable",
                        space.0
                    )));
                }
                Err(RuleTargetError::Failed(format!(
                    "Space #{} does not exist in the display inventory",
                    space.0
                )))
            }
            spool_domain::RuleSpaceTarget::Index(index) => {
                let Some(spaces) = window_display.spaces.as_ref() else {
                    return Err(RuleTargetError::Deferred(format!(
                        "display {} has no readable Space inventory",
                        window_display.id.0
                    )));
                };
                let Some(space) = spool_domain::space_at_index(window_display, index) else {
                    return Err(RuleTargetError::Failed(format!(
                        "Space index out of range: display {} lists {} Spaces",
                        window_display.id.0,
                        spaces.len()
                    )));
                };
                Ok((space, window_display.clone()))
            }
        }
    }

    pub(in crate::engine_host) fn note_first_window_observed(
        &mut self,
        pid: ProcessId,
        window_id: WindowId,
    ) -> bool {
        self.rule_ledgers.note_first_window(pid, window_id)
    }

    /// The user toggled a window a rule had marked `ignore`.
    ///
    /// The toggle resolves the window from one live system focus read, exactly
    /// like every other focus-dependent command. Only while the rule's session
    /// override is still in place. The override is cleared and the
    /// window is adopted as user-floating; the decision becomes terminal so
    /// the rule is never replayed.
    pub(in crate::engine_host) fn toggle_rule_ignored_window(&mut self) -> Option<WindowClass> {
        if !self.rule_set.enabled || self.rule_set.rules.is_empty() {
            return None;
        }
        let window_id = self.live_focused_window_id().ok().flatten()?;
        let logical = legacy_surface_to_logical(window_id);
        let ignored_by_rule = matches!(
            self.rule_ledgers.decisions.get(logical),
            Some(RuleDecision::Matched { rule, .. }) if rule.action == RuleAction::Ignore
        );
        if !ignored_by_rule
            || self.spaces.rule_class_override(logical) != Some(WindowClass::Ignored)
        {
            return None;
        }
        let layer = self.spaces.adopt_rule_ignored_window(logical)?;
        self.rule_ledgers.decisions.mark_user_overridden(logical);
        Some(layer)
    }

    pub(in crate::engine_host) fn report_rule_decision(
        &self,
        window_id: WindowId,
        rule: &RuleRef,
        application: RuleApplication,
        detail: Option<&str>,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("rule".into(), rule.index.to_string());
        if let Some(name) = &rule.name {
            fields.insert("name".into(), name.clone());
        }
        fields.insert("window".into(), window_id.0.to_string());
        fields.insert("action".into(), rule.action.as_str().into());
        fields.insert("result".into(), application.as_str().into());
        if let Some(detail) = detail {
            fields.insert("reason".into(), detail.to_owned());
        }
        // Window titles are private facts: they never enter a diagnostic body.
        self.diagnostics.report(DiagnosticEvent::new(
            match application {
                RuleApplication::Failed => spool_domain::DiagnosticLevel::Error,
                _ => spool_domain::DiagnosticLevel::Notice,
            },
            "window rule decision",
            fields,
            BTreeMap::new(),
        ));
    }
}
