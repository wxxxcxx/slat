use super::*;
use crate::identity_bridge::legacy_surface_to_logical;

/// Project the pure `RuleFacts` into the wire shape `spool rules explain`
/// prints. A known-absent string stays distinct from an unreadable one.
fn rule_facts_report(facts: &RuleFacts) -> spool_ipc::RuleFactsReport {
    fn optional_string(fact: &FactValue<Option<String>>) -> spool_ipc::RuleFactReport {
        match fact {
            FactValue::Unknown => spool_ipc::RuleFactReport {
                known: false,
                value: None,
            },
            FactValue::Known(value) => spool_ipc::RuleFactReport {
                known: true,
                value: value.clone(),
            },
        }
    }
    fn boolean(fact: &FactValue<bool>) -> spool_ipc::RuleFactReport {
        match fact {
            FactValue::Unknown => spool_ipc::RuleFactReport {
                known: false,
                value: None,
            },
            FactValue::Known(value) => spool_ipc::RuleFactReport {
                known: true,
                value: Some(value.to_string()),
            },
        }
    }
    spool_ipc::RuleFactsReport {
        bundle_id: optional_string(&facts.bundle_id),
        app_name: optional_string(&facts.app_name),
        title: optional_string(&facts.title),
        subrole: optional_string(&facts.subrole),
        first_window_of_app: boolean(&facts.first_window_of_app),
        fullscreen: boolean(&facts.fullscreen),
        minimized: boolean(&facts.minimized),
    }
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Explain one window's rule facts, matched rule and application state.
    ///
    /// Unlike `dump`, this deliberately reads the window's current facts: the
    /// command exists to answer "why did (or didn't) a rule move this window".
    /// A read failure is reported as `exists = None`/missing facts, never as a
    /// clean "window does not exist" (ADR-0032).
    pub(crate) fn explain_rule_window(&self, window_id: WindowId) -> spool_ipc::RuleExplainReport {
        let mut notes = Vec::new();
        let (live, read_failed) = match self.desktop.live_window(window_id) {
            Ok(live) => (live, false),
            Err(error) => {
                notes.push(format!("window facts are unreadable: {error}"));
                (None, true)
            }
        };
        let managed = self
            .spaces
            .window_container_id(legacy_surface_to_logical(window_id))
            .is_some();
        let known_to_engine = managed
            || self
                .rule_ledgers
                .decisions
                .contains(legacy_surface_to_logical(window_id))
            || self
                .spaces
                .rule_class_override(legacy_surface_to_logical(window_id))
                .is_some();
        let exists = match &live {
            Some(_) => Some(true),
            // An unreadable facts read leaves existence unknown; a readable
            // absence is "does not exist".
            None if read_failed => None,
            None => Some(false),
        };
        if exists == Some(false) {
            notes.push("no window with this id is in the current inventory".into());
        }
        if live.is_none() && exists == Some(false) && known_to_engine {
            notes.push("the platform no longer lists this window; its rule state is stale".into());
        }

        let facts = match &live {
            Some(live) => {
                let bundle_id = match self.desktop.application_bundle_id(live.window.pid) {
                    Ok(bundle_id) => FactValue::Known(bundle_id),
                    Err(_) => FactValue::Unknown,
                };
                let first_window = self
                    .rule_ledgers
                    .first_window_for(live.window.pid)
                    .map(|first| first == window_id);
                let mut facts =
                    RuleFacts::for_live_window(live, bundle_id, first_window.unwrap_or(true));
                if first_window.is_none() {
                    // Explain never records the first-window observation; an
                    // unobserved pid is "unknown", not a guess.
                    facts.first_window_of_app = FactValue::Unknown;
                }
                Some(rule_facts_report(&facts))
            }
            None => None,
        };

        let raw_decision = self
            .rule_ledgers
            .decisions
            .get(legacy_surface_to_logical(window_id));
        let decision = raw_decision.map(|decision| match decision {
            RuleDecision::NoMatch => spool_ipc::RuleDecisionReport {
                rule: None,
                application: None,
                detail: None,
            },
            RuleDecision::NotAdopted => spool_ipc::RuleDecisionReport {
                rule: None,
                application: Some("notAdopted".into()),
                detail: None,
            },
            RuleDecision::Undone => spool_ipc::RuleDecisionReport {
                rule: None,
                application: Some("undone".into()),
                detail: None,
            },
            RuleDecision::Matched {
                rule,
                application,
                detail,
            } => spool_ipc::RuleDecisionReport {
                rule: Some(spool_ipc::DumpRule {
                    index: rule.index,
                    name: rule.name.clone(),
                    action: rule.action.as_str().to_owned(),
                }),
                application: Some(application.as_str().to_owned()),
                detail: detail.clone(),
            },
        });

        let undone = matches!(raw_decision, Some(RuleDecision::Undone));
        if !self.rule_set.enabled {
            notes.push("window rules are disabled (windowRules.enabled = false)".into());
        }
        if undone {
            notes.push(
                "returned by spool rules undo; rules will not evaluate it again this session"
                    .into(),
            );
        }
        if raw_decision.is_none() && self.rule_set.enabled && exists != Some(false) {
            notes.push("no rule decision recorded yet".into());
        }
        if matches!(raw_decision, Some(RuleDecision::NotAdopted)) {
            if self.rule_set.adopt_existing {
                notes.push(
                    "the window existed when the daemon started but was outside the visible Space; \
                    ADR-0034 gives it no current AX facts, so it was not adopted (its Space was not guessed)"
                        .into(),
                );
            } else {
                notes.push(
                    "the window existed when the daemon started; adoptExisting=false, so rules did not evaluate it"
                        .into(),
                );
            }
        }
        let source = self.rule_source_label(window_id);
        if source.as_deref() == Some("startup")
            && matches!(
                raw_decision,
                Some(RuleDecision::Matched {
                    application: RuleApplication::Pending
                        | RuleApplication::Applied
                        | RuleApplication::Deferred,
                    ..
                })
            )
        {
            notes.push(
                "adopted at startup: the window existed when the daemon started and adoptExisting=true"
                    .into(),
            );
        }
        if !managed && !undone && exists != Some(false) {
            notes.push("Spool is not managing this window".into());
        }

        spool_ipc::RuleExplainReport {
            window_id: window_id.0,
            exists,
            managed,
            rules_enabled: self.rule_set.enabled,
            undone,
            source,
            facts,
            decision,
            notes,
        }
    }

    /// Move one window back to its display's visible Space and clear its rule
    /// state (`spool rules undo`).
    ///
    /// This deliberately depends on live facts only: after a daemon restart the
    /// session Decision is gone, but the window and its Space membership are
    /// still readable. The platform move goes through the same readback rule as
    /// every other Space move (ADR-0013) and the engine commit reuses
    /// [`Self::commit_confirmed_container_move`].
    pub(crate) fn undo_rule_window(&mut self, window_id: WindowId) -> spool_ipc::RuleUndoReport {
        let mut report = spool_ipc::RuleUndoReport {
            window_id: window_id.0,
            outcome: "failed".into(),
            target_space: None,
            from_space: None,
            cleared_decision: false,
            cleared_class_override: false,
            detail: None,
        };
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                report.outcome = "unreadable".into();
                report.detail = Some(format!("display inventory is unreadable: {error}"));
                self.report_rule_undo(&report);
                return report;
            }
        };
        match self.desktop.live_window(window_id) {
            Ok(Some(_)) => {}
            Ok(None) => {
                report.outcome = "notFound".into();
                report.detail = Some("no window with this id is in the current inventory".into());
                self.report_rule_undo(&report);
                return report;
            }
            Err(error) => {
                report.outcome = "unreadable".into();
                report.detail = Some(format!("window facts are unreadable: {error}"));
                self.report_rule_undo(&report);
                return report;
            }
        };
        let spaces = match self.desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) => spaces,
            Ok(None) => {
                report.outcome = "unreadable".into();
                report.detail = Some("the window's Space membership is unreadable".into());
                self.report_rule_undo(&report);
                return report;
            }
            Err(error) => {
                report.outcome = "unreadable".into();
                report.detail = Some(format!(
                    "the window's Space membership is unreadable: {error}"
                ));
                self.report_rule_undo(&report);
                return report;
            }
        };

        // The visible Space the rule should return the window to: the Owner
        // Display of the window's live Spaces, then the engine's Space owner,
        // then the focus display.
        let window_display = self.rule_owner_display(
            &displays,
            Some(&spaces),
            self.spaces
                .window_space(legacy_surface_to_logical(window_id)),
        );
        let Some(target_display) = window_display else {
            report.outcome = "unreadable".into();
            report.detail = Some("the window's display could not be resolved".into());
            self.report_rule_undo(&report);
            return report;
        };
        let Some(target_space) = target_display.current_space else {
            report.outcome = "unreadable".into();
            report.detail = Some(format!(
                "display {} reports no visible Space",
                target_display.id.0
            ));
            self.report_rule_undo(&report);
            return report;
        };
        report.target_space = Some(target_space.0);
        // "Was" is a Space the window is leaving, never the target a
        // transition already added.
        let source_space = spaces.iter().copied().find(|space| *space != target_space);
        report.from_space = source_space
            .or_else(|| spaces.first().copied())
            .map(|space| space.0);

        let already_visible =
            !spaces.is_empty() && spaces.iter().all(|space| *space == target_space);
        if already_visible {
            report.outcome = "alreadyVisible".into();
            // A visible window with no rule state needs no undo at all: do not
            // silently remove it from future rule evaluation.
            let has_rule_state = self
                .rule_ledgers
                .decisions
                .get(legacy_surface_to_logical(window_id))
                .is_some_and(|decision| !matches!(decision, RuleDecision::Undone))
                || self
                    .spaces
                    .rule_class_override(legacy_surface_to_logical(window_id))
                    .is_some();
            if has_rule_state {
                self.clear_rule_state(window_id, &mut report);
                self.scheduler
                    .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
                if self.desktop_io_enabled {
                    self.sync_visible_spaces(true);
                }
            }
            self.report_rule_undo(&report);
            return report;
        }

        let engine_source = self
            .spaces
            .window_container_id(legacy_surface_to_logical(window_id));
        let readback =
            self.dispatch_space_move_and_readback(&[window_id], source_space, target_space);
        match readback.dispatch {
            WindowSpaceMoveOutcome::Unsupported => {
                report.outcome = "unsupported".into();
                report.detail = Some("the platform cannot move windows between Spaces".into());
                self.report_rule_undo(&report);
                return report;
            }
            WindowSpaceMoveOutcome::Failed => {
                report.outcome = "failed".into();
                report.detail = Some("the platform refused the Space move".into());
                self.report_rule_undo(&report);
                return report;
            }
            WindowSpaceMoveOutcome::Dispatched | WindowSpaceMoveOutcome::Indeterminate => {}
        }
        if !readback.confirmed {
            report.outcome = "failed".into();
            report.detail = Some(format!(
                "the platform did not confirm the window in Space #{} before the settle timeout",
                target_space.0
            ));
            // The write may still land; a later reconcile must own the result
            // instead of leaving the engine on a stale membership.
            self.scheduler
                .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
            self.report_rule_undo(&report);
            return report;
        }

        let commit_failed = if let Some((engine_source_space, container)) = engine_source {
            if let Err(rejection) = self.commit_confirmed_container_move(
                engine_source_space,
                target_space,
                container,
                &target_display,
            ) {
                // The user-visible move succeeded; the engine commit did not.
                // Report partial success with the reason instead of a clean
                // "moved" (failure is visible, never silent).
                self.scheduler
                    .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
                self.report_error(
                    "window rule undo commit failed",
                    format!(
                        "confirmed platform membership did not match the engine container: {rejection:?}"
                    ),
                );
                report.detail = Some(
                    "the window moved back, but the engine membership will be corrected by the next reconcile"
                        .into(),
                );
                true
            } else {
                false
            }
        } else {
            false
        };

        report.outcome = if commit_failed { "partial" } else { "moved" }.into();
        self.clear_rule_state(window_id, &mut report);
        // Undo moved the window back to its source Space (ADR-0024).
        self.standins.retire(legacy_surface_to_logical(window_id));
        self.scheduler
            .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
        if self.desktop_io_enabled {
            self.sync_visible_spaces(true);
        }
        self.report_rule_undo(&report);
        report
    }

    /// Replace the session Decision with a terminal `Undone` marker and clear
    /// the class override an undo owns.
    ///
    /// `Undone` is what keeps a still-matching rule from moving the window
    /// straight back (ADR-0032); it lives in the Decision ledger so `explain`
    /// and `status --windows` read the same state.
    fn clear_rule_state(&mut self, window_id: WindowId, report: &mut spool_ipc::RuleUndoReport) {
        let previous = self
            .rule_ledgers
            .decisions
            .get(legacy_surface_to_logical(window_id));
        report.cleared_decision =
            previous.is_some_and(|decision| !matches!(decision, RuleDecision::Undone));
        report.cleared_class_override = self
            .spaces
            .clear_rule_class_override(legacy_surface_to_logical(window_id))
            .is_some();
        self.rule_ledgers.take_move_attempt(window_id);
        self.rule_ledgers
            .decisions
            .insert(legacy_surface_to_logical(window_id), RuleDecision::Undone);
    }

    fn report_rule_undo(&self, report: &spool_ipc::RuleUndoReport) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), report.window_id.to_string());
        fields.insert("outcome".into(), report.outcome.clone());
        if let Some(target) = report.target_space {
            fields.insert("targetSpace".into(), target.to_string());
        }
        if let Some(from) = report.from_space {
            fields.insert("fromSpace".into(), from.to_string());
        }
        if report.cleared_decision {
            fields.insert("clearedDecision".into(), "true".into());
        }
        if report.cleared_class_override {
            fields.insert("clearedClassOverride".into(), "true".into());
        }
        if let Some(detail) = &report.detail {
            fields.insert("reason".into(), detail.clone());
        }
        let level = match report.outcome.as_str() {
            "moved" | "alreadyVisible" => spool_domain::DiagnosticLevel::Notice,
            _ => spool_domain::DiagnosticLevel::Error,
        };
        // Window titles are private facts: they never enter a diagnostic body.
        self.diagnostics.report(DiagnosticEvent::new(
            level,
            "window rule undo",
            fields,
            BTreeMap::new(),
        ));
    }
}
