use super::*;

/// Whether two container identities describe the same layer membership.
///
/// A Tiling node id is derived from its slot, so another window leaving the
/// same chain legitimately changes it; only the layer matters there. A
/// Floating container is identified by its window.
fn same_container_kind(left: ContainerId, right: ContainerId) -> bool {
    match (left, right) {
        (ContainerId::Tiling(_), ContainerId::Tiling(_)) => true,
        (ContainerId::Floating(a), ContainerId::Floating(b)) => a == b,
        _ => false,
    }
}

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    pub(in crate::engine_host) fn apply_pending_rule_move(
        &mut self,
        window_id: WindowId,
        rule: &RuleRef,
        displays: &[DisplayInfo],
    ) -> Option<DisplayInfo> {
        let logical = self.resolve_surface_unowned(window_id);
        // A dispatched move already took the window off the visible Space and
        // the readback is the only remaining fact; re-checking writability
        // there would veto the rule for the state its own write produced.
        let in_flight = self.rule_move_in_flight(logical);
        let live = match self.desktop.live_window(window_id) {
            Ok(Some(live)) => live,
            Ok(None) => {
                // The window vanished; a decision for a window that no longer
                // exists has no action to apply (retain_open normally drops it).
                self.rule_ledgers.decisions.remove(logical);
                self.rule_ledgers.take_move_attempt(logical);
                return None;
            }
            Err(_) if in_flight => {
                self.spend_rule_move_attempt(window_id, rule, "window facts unreadable");
                return None;
            }
            Err(_) => {
                // Nothing was written yet, so an unreadable fact is a missing
                // fact, not a failed action (ADR-0032).
                self.defer_rule_action(window_id, rule, "window facts unreadable");
                return None;
            }
        };
        if !in_flight {
            // Fullscreen/minimized/hidden windows defer until writable (Q16);
            // Slat never exits full screen or wakes the window on its own.
            if !live.is_layout_writable() {
                // Remember a fullscreen deferral so leaving full screen can
                // re-base the origin. A later tick must not clear it just
                // because AX briefly reports the window as unwritable.
                if live.is_full_screen {
                    self.rule_ledgers
                        .open_move_attempt(logical)
                        .deferred_fullscreen = true;
                }
                self.defer_rule_action(window_id, rule, RULE_WINDOW_NOT_WRITABLE);
                return None;
            }
            // `slot` only describes a Window Chain position; a window that
            // cannot tile fails the whole action instead of being forced in.
            if rule.action.slot().is_some() && !live.is_tiling_eligible() {
                self.fail_rule_action(
                    window_id,
                    rule,
                    "slot requires a tiling-eligible window; the action was not partially applied",
                );
                return None;
            }
        }
        // Before a container exists, the origin recorded at Defer time is the
        // only way to notice that the user moved the window while the action
        // waited (ADR-0032).
        if let Some(attempt) = self.rule_ledgers.move_attempt(logical)
            && let Some(origin) = attempt.source_space
            && let Ok(Some(spaces)) = self.desktop.spaces_of_window(window_id)
            && !spaces.is_empty()
            && !spaces.contains(&origin)
            && !attempt
                .target_space
                .is_some_and(|target| spaces.contains(&target))
        {
            // Leaving full screen returns the window from its dedicated
            // fullscreen Space to a user Space. That membership change is the
            // transition the rule waited for, not a user move; a user move
            // would land outside the visible Spaces and stays abandoned.
            let visible_spaces = displays
                .iter()
                .filter_map(|display| display.current_space)
                .collect::<BTreeSet<_>>();
            let fullscreen_transition = attempt.deferred_fullscreen
                && !live.is_full_screen
                && spaces.iter().any(|space| visible_spaces.contains(space));
            if fullscreen_transition {
                // Re-base the episode on the visible Space the window landed
                // in. The engine may still model the fullscreen Space for a
                // tick; the normal "engine Space does not match live
                // membership yet" defer keeps the action alive until it
                // reclassifies. The container belonged to the fullscreen
                // Space, so it is cleared with the origin.
                let landed = spaces
                    .iter()
                    .find(|space| visible_spaces.contains(space))
                    .copied();
                if let Some(attempt) = self.rule_ledgers.move_attempt_mut(logical) {
                    attempt.source_space = landed;
                    attempt.container = None;
                    attempt.deferred_fullscreen = false;
                }
            } else if !self.deferred_live_space_is_rule_target(rule, displays, origin, &spaces) {
                // The window left the Space the rule was decided in without
                // reaching the rule's target: the user moved it.
                self.abandon_rule_action(window_id, rule);
                return None;
            }
        }
        let Some((source_space, container)) = self.spaces.window_container_id(logical) else {
            // No classification has given this window a container yet. That is
            // still a failed tick, so it spends the bounded retry instead of
            // leaving the decision Pending forever.
            self.spend_rule_move_attempt(window_id, rule, "window has no container identity yet");
            return None;
        };

        // One Owner Display derivation for the window serves both the index
        // target and the cross-display check; the engine Space is the fallback
        // when live membership cannot be read (Q3).
        let Some(window_display) = self.rule_window_display(displays, window_id, source_space)
        else {
            self.spend_rule_move_attempt(window_id, rule, "the window's display is unreadable");
            return None;
        };

        // A dispatched attempt keeps the target it wrote: re-resolving an
        // index after a Space reorder would compare readback to a new Space.
        let (target_space, target_display) = if in_flight {
            let Some(target_space) = self
                .rule_ledgers
                .move_attempt(logical)
                .and_then(|attempt| attempt.target_space)
            else {
                self.spend_rule_move_attempt(window_id, rule, "the dispatched target is missing");
                return None;
            };
            let display = slat_platform_api::legacy::owner_display(displays, target_space)
                .cloned()
                .unwrap_or_else(|| window_display.clone());
            (target_space, display)
        } else {
            match rule.action.space_target() {
                Some(target) => {
                    match self.resolve_rule_space_target(target, &window_display, displays) {
                        Ok(resolved) => resolved,
                        Err(RuleTargetError::Deferred(reason)) => {
                            self.defer_rule_action(window_id, rule, &reason);
                            return None;
                        }
                        Err(RuleTargetError::Failed(reason)) => {
                            self.fail_rule_action(window_id, rule, &reason);
                            return None;
                        }
                    }
                }
                None => (source_space, window_display.clone()),
            }
        };

        // TODO(multi-display ticket 05): ticket 05 owns cross-display move
        // targets, insertion and readback. Until it lands, a rule move stays on
        // the window's own display instead of inventing a second
        // window→display rule here.
        if target_display.id != window_display.id {
            self.fail_rule_action(
                window_id,
                rule,
                "cross-display rule moves are not supported yet; see multi-display ticket 05",
            );
            return None;
        }

        // Same Space: a `slot` reorder (or a redundant `space` target) needs
        // no platform write and no membership readback.
        if target_space == source_space {
            self.rule_ledgers.take_move_attempt(logical);
            if let Some(slot) = rule.action.slot()
                && self
                    .spaces
                    .insert_window_at_slot(target_space, logical, slot)
                    .is_none()
            {
                self.fail_rule_action(
                    window_id,
                    rule,
                    "the window has no Window Chain slot in its Space",
                );
                return None;
            }
            self.rule_ledgers.decisions.mark_applied(logical);
            self.report_rule_decision(window_id, rule, RuleApplication::Applied, None);
            return Some(target_display);
        }

        let attempt = match self.rule_ledgers.move_attempt(logical) {
            Some(attempt) if attempt.source_space.is_some() => {
                // Once the platform write is dispatched, the engine source is
                // the Space the write started from and must still match. A
                // Deferred attempt only records the Visible Space it was
                // decided in; the engine may still be reclassifying after a
                // Space transition, which is not a user action.
                let source_matches =
                    !attempt.dispatched || attempt.source_space == Some(source_space);
                let layer_matches = attempt
                    .container
                    .is_none_or(|stored| same_container_kind(stored, container));
                if !source_matches || !layer_matches {
                    // The window is no longer in the Space or layer this move
                    // started from: the user moved it or switched its layer.
                    self.abandon_rule_action(window_id, rule);
                    return None;
                }
                attempt
            }
            Some(attempt) => attempt,
            None => RuleMoveAttempt {
                source_space: Some(source_space),
                container: Some(container),
                target_space: None,
                attempts: 0,
                dispatched: false,
                deferred_fullscreen: false,
            },
        };

        // Live membership is the only fact that may confirm or veto the move.
        let live_spaces = match self.desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) => spaces,
            Ok(None) | Err(_) => {
                // An unreadable readback neither confirms nor refutes the
                // dispatched write: an in-flight move spends one bounded
                // attempt; a move that was never dispatched simply defers.
                if attempt.dispatched {
                    self.spend_rule_move_attempt(
                        window_id,
                        rule,
                        "live Space membership is unreadable",
                    );
                } else {
                    self.defer_rule_action(window_id, rule, "live Space membership is unreadable");
                }
                return None;
            }
        };
        if live_spaces.contains(&target_space) && !live_spaces.contains(&source_space) {
            self.commit_rule_move(
                window_id,
                rule,
                RuleMoveCommit {
                    source_space,
                    target_space,
                    container,
                    source_display: &window_display,
                    target_display: &target_display,
                },
            );
            return Some(target_display);
        }
        if live_spaces.is_empty() {
            if attempt.dispatched {
                self.spend_rule_move_attempt(window_id, rule, "live Space membership is empty");
            } else {
                self.defer_rule_action(window_id, rule, "live Space membership is empty");
            }
            return None;
        }
        let origin = attempt.source_space.unwrap_or(source_space);
        if !live_spaces.contains(&origin) {
            // Neither the target nor the Space the rule was decided in: the
            // user moved the window while the rule was waiting, deferred or
            // dispatched.
            self.abandon_rule_action(window_id, rule);
            return None;
        }
        if !live_spaces.contains(&source_space) {
            // The engine still models the old Space after a transition. Let
            // the next pass reclassify it instead of overriding the user.
            self.defer_rule_action(
                window_id,
                rule,
                "engine Space does not match live membership yet",
            );
            return None;
        }

        if !attempt.dispatched {
            // Capture AX facts before the write invalidates the snapshot, and
            // keep them on the source Space so the later commit can seed the
            // target without a post-move live read.
            if let Some(facts) = self.moved_window_ax_facts(source_space, window_id) {
                self.bg_pipeline
                    .seed_hydrated_facts(source_space, window_id, facts);
            }
            match self
                .desktop
                .move_windows_to_space(&[window_id], target_space)
            {
                WindowSpaceMoveOutcome::Dispatched | WindowSpaceMoveOutcome::Indeterminate => {
                    self.rule_ledgers.set_move_attempt(
                        logical,
                        RuleMoveAttempt {
                            source_space: Some(source_space),
                            container: Some(container),
                            target_space: Some(target_space),
                            dispatched: true,
                            attempts: 1,
                            deferred_fullscreen: false,
                        },
                    );
                    self.rule_ledgers.decisions.mark_pending(
                        logical,
                        Some("waiting for Space membership readback".into()),
                    );
                    self.scheduler
                        .mark_dirty(slat_engine::DirtyReason::SpaceChanged);
                }
                WindowSpaceMoveOutcome::Unsupported => self.fail_rule_action(
                    window_id,
                    rule,
                    "the platform cannot move windows between Spaces",
                ),
                WindowSpaceMoveOutcome::Failed => {
                    self.fail_rule_action(window_id, rule, "the platform refused the Space move")
                }
            }
            return None;
        }

        self.spend_rule_move_attempt(window_id, rule, "Space move was not confirmed");
        None
    }

    /// Spend one bounded attempt. The write is never re-sent; after
    /// [`RULE_MOVE_MAX_ATTEMPTS`] the action is terminally `Failed` with the
    /// window left where the platform kept it (Q9).
    fn spend_rule_move_attempt(&mut self, window_id: WindowId, rule: &RuleRef, reason: &str) {
        let logical = self.resolve_surface_unowned(window_id);
        let attempts = {
            let attempt = self.rule_ledgers.open_move_attempt(logical);
            attempt.attempts = attempt.attempts.saturating_add(1);
            attempt.attempts
        };
        if attempts >= RULE_MOVE_MAX_ATTEMPTS {
            self.fail_rule_action(
                window_id,
                rule,
                &format!("{reason}; gave up after {RULE_MOVE_MAX_ATTEMPTS} reconcile ticks"),
            );
            return;
        }
        self.rule_ledgers
            .decisions
            .mark_pending(logical, Some(reason.to_owned()));
        self.scheduler
            .mark_dirty(slat_engine::DirtyReason::SpaceChanged);
    }

    /// Commit engine membership only after the live read confirms the move
    /// (ADR-0013), then apply the slot and rebuild stand-ins (ADR-0024).
    fn commit_rule_move(
        &mut self,
        window_id: WindowId,
        rule: &RuleRef,
        commit: RuleMoveCommit<'_>,
    ) {
        if let Err(rejection) = self.commit_confirmed_container_move(
            commit.source_space,
            commit.target_space,
            commit.container,
            commit.target_display,
        ) {
            self.fail_rule_action(
                window_id,
                rule,
                &format!(
                    "confirmed platform membership did not match the engine container: {rejection:?}"
                ),
            );
            return;
        }
        let logical = self.resolve_surface_unowned(window_id);
        let captured_facts = self
            .bg_pipeline
            .hydrated_facts(commit.source_space, window_id)
            .cloned()
            .map(|facts| (window_id, facts))
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        let _ = self.mark_moved_windows_background_prelayout(
            &[logical],
            commit.source_space,
            commit.target_space,
            &captured_facts,
        );
        if let Some(slot) = rule.action.slot()
            && self
                .spaces
                .insert_window_at_slot(commit.target_space, logical, slot)
                .is_none()
        {
            self.fail_rule_action(
                window_id,
                rule,
                "the window has no Window Chain slot in the target Space",
            );
            return;
        }
        self.rule_ledgers.take_move_attempt(logical);
        // The proxy belonged to the source Space (ADR-0024).
        self.standins.retire(logical);
        self.rule_ledgers.decisions.mark_applied(logical);
        self.report_rule_decision(window_id, rule, RuleApplication::Applied, None);
        if matches!(
            rule.action,
            RuleAction::Space { follow: true, .. } | RuleAction::SpaceAtSlot { follow: true, .. }
        ) && !self.follow_rule_move(
            window_id,
            commit.source_space,
            commit.source_display,
            commit.target_space,
            commit.target_display,
        ) {
            // The Space move itself is confirmed and committed; only the
            // follow failed, so the decision stays Applied with its own
            // switch/verification diagnostic.
        }
    }

    /// The engine half of a confirmed move: create the target Space only now
    /// and move the container. Shared by the command move path and rule moves
    /// so both apply exactly the same ADR-0013 commit.
    pub(in crate::engine_host) fn commit_confirmed_container_move(
        &mut self,
        source_space: SpaceId,
        target_space: SpaceId,
        container: ContainerId,
        target_display: &DisplayInfo,
    ) -> Result<(), slat_platform_api::legacy::ContainerSpaceMoveRejection> {
        self.spaces.ensure_space(target_space);
        let target_focus = self.spaces.focus_in_space(target_space, self.focus_event());
        match self.spaces.move_container_to_space(
            source_space,
            target_space,
            container,
            target_display.visible_frame,
            false,
            target_focus,
        ) {
            slat_platform_api::legacy::ContainerSpaceMoveOutcome::Moved => Ok(()),
            slat_platform_api::legacy::ContainerSpaceMoveOutcome::Rejected(rejection) => {
                Err(rejection)
            }
        }
    }

    /// Whether a dispatched rule move is waiting for membership readback. The
    /// membership reconciler must leave such a window in its source Space
    /// until the rule commits or its bounded retry fails.
    pub(in crate::engine_host) fn rule_move_in_flight(&self, logical: LogicalWindowId) -> bool {
        self.rule_ledgers.move_in_flight(logical)
    }
}
