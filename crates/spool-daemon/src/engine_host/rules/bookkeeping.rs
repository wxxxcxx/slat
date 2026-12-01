use super::*;

/// How many reconcile ticks a dispatched rule move waits for membership
/// readback before it fails (Q9: about three dirty ticks).
pub(in crate::engine_host) const RULE_MOVE_MAX_ATTEMPTS: u8 = 3;
pub(in crate::engine_host) const RULE_WINDOW_NOT_WRITABLE: &str = "window is not writable yet";

#[derive(Debug, Clone, Copy, Default)]
pub(in crate::engine_host) struct RuleMoveAttempt {
    /// The window's source Space, recorded when the rule first deferred or
    /// dispatched. A different Space at commit time means the user moved the
    /// window and the rule gives up (ADR-0032).
    pub(in crate::engine_host) source_space: Option<SpaceId>,
    /// The container the window occupied when the attempt started. Only a
    /// layer change counts as a user override; Tiling node ids move when
    /// neighbours leave the chain.
    pub(in crate::engine_host) container: Option<ContainerId>,
    /// The Space the platform write targeted, frozen at dispatch so a later
    /// Space reorder cannot change what the readback is compared against.
    pub(in crate::engine_host) target_space: Option<SpaceId>,
    /// Reconcile ticks this episode has spent without progress. Every failed
    /// tick spends one, so a decision can never wait forever (Q9).
    pub(in crate::engine_host) attempts: u8,
    /// Whether `move_windows_to_space` was already dispatched. Retries only
    /// read membership; they never re-send the write.
    pub(in crate::engine_host) dispatched: bool,
    /// The window was fullscreen when this attempt deferred. Leaving full
    /// screen moves the window from its dedicated fullscreen Space back to a
    /// user Space; that membership change is the transition the rule waited
    /// for, not a user move, so the origin is re-based instead of abandoned.
    pub(in crate::engine_host) deferred_fullscreen: bool,
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(in crate::engine_host) fn retain_rule_ledgers(&mut self, inventory: &BTreeSet<WindowId>) {
        let mut open = inventory.clone();
        open.extend(self.engine.managed_window_ids());
        self.rule_decisions.retain_open(&open);
        // A window id can be reused after its window closes; dropping a stale
        // startup id keeps `ruleSource` honest instead of labelling the new
        // window as one that existed at startup.
        self.rule_startup_windows
            .retain(|window_id| open.contains(window_id));
        self.rule_startup_adoptable
            .retain(|window_id| open.contains(window_id));
        self.rule_move_attempts
            .retain(|window_id, _| open.contains(window_id));
        self.engine.retain_rule_class_overrides(&open);
    }

    pub(in crate::engine_host) fn observe_managed_applications(&mut self, window_ids: &[WindowId]) {
        let mut seen = BTreeSet::new();
        let mut pids = Vec::new();
        for window_id in window_ids {
            let Ok(Some(live)) = self.desktop.live_window(*window_id) else {
                continue;
            };
            if seen.insert(live.window.pid) {
                pids.push(live.window.pid);
            }
        }
        self.managed_processes = pids.clone();
        for failure in self.observer.observe_applications(&pids) {
            self.report_observation_failure(&failure);
        }
    }

    /// Cover an application the system just launched or activated.
    ///
    /// A newly launched application is not managed yet, so the reconcile's
    /// `observe_managed_applications` cannot see it: its first window would
    /// only be discovered by the one-second Session Window Set poll. Attaching
    /// the observer here means `AXWindowCreated` arrives while that first
    /// window is still being created, and the appeared fast path can place it
    /// from one live read. Registration failures are diagnosed with their
    /// polling fallback instead of silently degrading.
    pub(in crate::engine_host) fn observe_application_event(&mut self, pid: ProcessId) {
        for failure in self.observer.observe_application_event(pid) {
            self.report_observation_failure(&failure);
        }
    }

    /// Evaluate window rules before the classifier sees this display's windows.
    ///
    /// Rules act only on windows with no decision yet; a `Deferred` decision is
    /// retried once the window becomes writable. `NoMatch` and terminal states
    /// are never re-evaluated, so a user's later manual change is not undone
    /// (ADR-0032).
    pub(in crate::engine_host) fn apply_window_rules(&mut self, display: &DisplayInfo) {
        // The bundled default has no rules: pay no extra fact read then.
        if !self.rule_set.enabled || self.rule_set.rules.is_empty() {
            return;
        }
        if !self.rule_baseline_ready && !self.ensure_rule_baseline() {
            return;
        }
        for live in self.rule_candidate_live_windows(display) {
            self.evaluate_rule_for_window(&live, display.current_space);
        }
        self.schedule_pending_rule_moves();
    }

    /// A move decision recorded outside a full reconcile (the focus-display
    /// adoption command path) still owes a dispatch. Marking the scheduler
    /// dirty gives the next engine tick the pass that dispatches it.
    fn schedule_pending_rule_moves(&mut self) {
        let pending = self.rule_decisions.iter().any(|(_, decision)| {
            matches!(
                decision,
                RuleDecision::Matched {
                    rule,
                    application: RuleApplication::Pending,
                    ..
                } if rule.action.is_move()
            )
        });
        if pending {
            self.scheduler
                .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
        }
    }

    /// Record the windows that existed when the daemon started.
    ///
    /// `adoptExisting = false` is the safe default: a daemon restart must not
    /// reorder the desktop, so every startup window gets a terminal
    /// `NotAdopted` decision. With `adoptExisting = true` only windows whose
    /// live Space membership names a currently visible Space are left for the
    /// rule pass. A window on another Space has no current AX facts
    /// (ADR-0034): adopting it would mean guessing its Space or matching
    /// retained facts, so it is marked `NotAdopted` instead.
    ///
    /// Returns false when the inventory or the visible-Space set could not be
    /// read, so rules wait for a readable pass instead of adopting windows
    /// they should leave alone.
    pub(in crate::engine_host) fn ensure_rule_baseline(&mut self) -> bool {
        let Ok(windows) = self.desktop.windows(WindowFilterOptions::all(), None) else {
            return false;
        };
        let visible_spaces = if self.rule_set.adopt_existing {
            match self.current_visible_spaces() {
                Some(spaces) => spaces,
                None => return false,
            }
        } else {
            BTreeSet::new()
        };
        let mut evaluated = 0usize;
        let mut not_adopted = 0usize;
        let mut membership_unreadable = 0usize;
        let mut outside_layer_scope = 0usize;
        for window in windows {
            let window_id = window.id;
            self.rule_startup_windows.insert(window_id);
            if !self.rule_set.adopt_existing {
                self.rule_decisions
                    .insert(window_id, RuleDecision::NotAdopted);
                not_adopted += 1;
                continue;
            }
            // Rules only consider normal-layer windows; other startup windows
            // need no decision because they can never become candidates.
            if window.layer != WindowLayer::Normal
                || !crate::debug_seam::system_probe_allows_window(&window)
            {
                outside_layer_scope += 1;
                continue;
            }
            match self.desktop.spaces_of_window(window_id) {
                Ok(Some(spaces)) => {
                    if spaces.iter().any(|space| visible_spaces.contains(space)) {
                        self.rule_startup_adoptable.insert(window_id);
                        evaluated += 1;
                    } else {
                        self.rule_decisions
                            .insert(window_id, RuleDecision::NotAdopted);
                        not_adopted += 1;
                    }
                }
                // A failed read is not "no Space" (ADR-0032): record no
                // decision and let a later readable pass decide.
                Ok(None) | Err(_) => membership_unreadable += 1,
            }
        }
        self.rule_baseline_ready = true;
        self.report_rule_startup_adoption(
            evaluated,
            not_adopted,
            membership_unreadable,
            outside_layer_scope,
        );
        true
    }

    /// The Spaces a display was showing when the daemon started.
    ///
    /// `None` means no display reported a current Space, which is an
    /// unreadable visible-Space set rather than an empty desktop.
    fn current_visible_spaces(&self) -> Option<BTreeSet<SpaceId>> {
        let displays = self.desktop.displays().ok()?;
        let spaces = displays
            .iter()
            .filter_map(|display| display.current_space)
            .collect::<BTreeSet<_>>();
        (!spaces.is_empty()).then_some(spaces)
    }

    /// One startup diagnostic that says why existing windows were or were not
    /// adopted. A window title never enters it.
    fn report_rule_startup_adoption(
        &self,
        evaluated: usize,
        not_adopted: usize,
        membership_unreadable: usize,
        outside_layer_scope: usize,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert(
            "adoptExisting".into(),
            self.rule_set.adopt_existing.to_string(),
        );
        fields.insert("evaluated".into(), evaluated.to_string());
        fields.insert("notAdopted".into(), not_adopted.to_string());
        fields.insert(
            "membershipUnreadable".into(),
            membership_unreadable.to_string(),
        );
        fields.insert("outsideLayerScope".into(), outside_layer_scope.to_string());
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            "window rule startup adoption",
            fields,
            BTreeMap::new(),
        ));
    }

    /// The current facts of every window a rule could act on.
    ///
    /// This intentionally does not require on-screen or writability: a
    /// fullscreen or minimized window can still match (Q16), and its move
    /// action is recorded as deferred until the window is writable. The
    /// display filter keeps it to this Visible Space's windows. Only current
    /// facts are used; retained AX facts have no `LiveWindow` entry here
    /// (ADR-0034).
    fn rule_candidate_live_windows(&self, display: &DisplayInfo) -> Vec<spool_domain::LiveWindow> {
        let Ok(windows) = self.desktop.windows(
            WindowFilterOptions::anywhere_any_window(),
            Some(&display.id),
        ) else {
            return Vec::new();
        };
        let window_ids = windows
            .into_iter()
            .filter(|window| {
                window.layer == WindowLayer::Normal
                    && crate::debug_seam::system_probe_allows_window(window)
            })
            .map(|window| window.id)
            .collect::<Vec<_>>();
        let visible_space = display.current_space;
        self.desktop
            .live_windows(&window_ids)
            .into_iter()
            .filter_map(|(_, live)| match live {
                Ok(Some(live)) => Some(live),
                // A failed or vanished read is not evidence for a rule
                // conclusion; no decision is recorded (ADR-0032).
                Ok(None) | Err(_) => None,
            })
            // Only this Visible Space's windows are rule candidates; a
            // minimized window stays one wherever it lives (Q16). A window on
            // another Space must not earn a Decision or enter the session
            // first-seen ledger: that semantic is settled elsewhere
            // (Q15/ADR-0017).
            .filter(|live| match self.desktop.spaces_of_window(live.id()) {
                Ok(Some(spaces)) if !spaces.is_empty() => {
                    live.is_minimized || visible_space.is_some_and(|space| spaces.contains(&space))
                }
                Ok(Some(_)) => live.is_minimized,
                Ok(None) | Err(_) => live.is_minimized || live.window.is_on_screen,
            })
            .collect()
    }

    pub(in crate::engine_host) fn evaluate_rule_for_window(
        &mut self,
        live: &spool_domain::LiveWindow,
        visible_space: Option<SpaceId>,
    ) {
        let window_id = live.id();
        if let Some(decision) = self.rule_decisions.get(window_id).cloned() {
            self.retry_deferred_rule_action(window_id, &decision, live);
            return;
        }
        if !self.startup_window_may_be_evaluated(window_id) {
            return;
        }
        let first_window = self.note_first_window_observed(live.window.pid, window_id);
        let bundle_id = match self.desktop.application_bundle_id(live.window.pid) {
            Ok(bundle_id) => FactValue::Known(bundle_id),
            Err(_) => FactValue::Unknown,
        };
        let facts = RuleFacts::for_live_window(live, bundle_id, first_window);
        match self.rule_set.evaluate(&facts) {
            RuleEvaluation::NoMatch => {
                self.rule_decisions.insert(window_id, RuleDecision::NoMatch);
            }
            // A required fact could not be read: no decision this pass; a
            // later readable pass evaluates again.
            RuleEvaluation::Unresolved => {}
            RuleEvaluation::Matched {
                index,
                name,
                action,
            } => {
                let rule = RuleRef {
                    index,
                    name,
                    action,
                };
                // Only a `space`/`slot` action writes the window or its
                // membership, so only it waits for writability. `ignore` and
                // `floating` are session class overrides: they can be decided
                // while a window is fullscreen, minimized or hidden, and
                // Spool never exits full screen or wakes the window to apply
                // them (Q16).
                if rule.action.is_move() && !live.is_layout_writable() {
                    self.remember_rule_move_origin(window_id, visible_space);
                    if live.is_full_screen {
                        self.rule_move_attempts
                            .entry(window_id)
                            .or_default()
                            .deferred_fullscreen = true;
                    }
                    self.defer_rule_action(window_id, &rule, RULE_WINDOW_NOT_WRITABLE);
                } else {
                    self.apply_rule_action(window_id, rule, visible_space);
                }
            }
        }
    }

    /// Resolve a startup window whose membership was unreadable during the
    /// baseline before letting it enter rule evaluation.
    ///
    /// A window is adoptable only if a current read proves it is on a visible
    /// Space. A readable non-visible membership becomes terminal `NotAdopted`;
    /// an unreadable one records nothing and waits, so a minimized window on a
    /// hidden Space can never slip into adoption later (ADR-0032/ADR-0034).
    fn startup_window_may_be_evaluated(&mut self, window_id: WindowId) -> bool {
        if !self.rule_set.adopt_existing
            || !self.rule_startup_windows.contains(&window_id)
            || self.rule_startup_adoptable.contains(&window_id)
        {
            return true;
        }
        let Some(visible) = self.current_visible_spaces() else {
            return false;
        };
        match self.desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) if spaces.iter().any(|space| visible.contains(space)) => {
                self.rule_startup_adoptable.insert(window_id);
                true
            }
            Ok(Some(_)) => {
                self.rule_decisions
                    .insert(window_id, RuleDecision::NotAdopted);
                false
            }
            Ok(None) | Err(_) => false,
        }
    }
}
