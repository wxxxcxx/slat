use super::{EngineHost, MaximizeExitAttempt};
use spool_domain::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, ManualReconcileOutcome, PauseReason,
    SystemEvent, WindowFactChange, WindowWriting,
};
use std::collections::{BTreeMap, BTreeSet};

/// A Manual Reconcile makes at most this many sync attempts (the first plus
/// one re-read after an unfinished pass). Each attempt uses the existing
/// bounded snapshot wait, so the whole call stays below the CLI's RPC timeout.
const MANUAL_RECONCILE_SYNC_ATTEMPTS: usize = 2;

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn on_window_fact(&mut self, change: WindowFactChange) {
        self.on_standin_control_window_fact(change);
        if matches!(
            change,
            WindowFactChange::Appeared(_)
                | WindowFactChange::Minimized(_)
                | WindowFactChange::Vanished(_)
        ) && (matches!(change, WindowFactChange::Appeared(_))
            || self
                .slot_drag
                .as_ref()
                .is_some_and(|drag| drag.tracks_window(change.window_id())))
        {
            self.cancel_slot_drag();
        }
        if matches!(
            change,
            WindowFactChange::Moved(_) | WindowFactChange::Resized(_)
        ) {
            let now = std::time::Instant::now();
            let window_id = change.window_id();
            // Compare the fact against the frame the write asked for instead of
            // trusting the suppression window alone (owner decision:
            // `.scratch/wm-research/window-management-comparison.md` §3.2). The
            // WindowServer's frame is the compositor's truth and stays readable
            // right after the write that invalidated the AX snapshot.
            let (decision, observed) = match self.layout_geometry_echoes.get(&window_id) {
                Some(echo) if now <= echo.suppress_until && echo.expects_fact(change) => {
                    let observed = echo
                        .expected_frame
                        .and_then(|_| self.desktop.window_server_frame(window_id));
                    (echo.decide(change, observed), observed)
                }
                _ => (super::EchoDecision::NotAnEcho, None),
            };
            match decision {
                super::EchoDecision::Absorbed => {
                    // The first absorbed fact of a suppression round is
                    // reported with the time the round has left; later facts in
                    // the same round are folded into that line so one layout
                    // pass cannot flood the log.
                    let notice = self
                        .layout_geometry_echoes
                        .get_mut(&window_id)
                        .and_then(|echo| {
                            if echo.diagnosed {
                                return None;
                            }
                            echo.diagnosed = true;
                            let evidence = match (echo.expected_frame, observed) {
                                (Some(_), Some(_)) => "matched",
                                (Some(_), None) => "unreadable",
                                (None, _) => "expectation-missing",
                            };
                            Some((
                                echo.window,
                                echo.generation,
                                evidence,
                                echo.suppress_until.saturating_duration_since(now),
                            ))
                        });
                    if let Some((window, generation, evidence, remaining)) = notice {
                        self.report_layout_echo_absorbed(
                            window,
                            generation,
                            fact_kind(change),
                            evidence,
                            remaining,
                        );
                    }
                    return;
                }
                super::EchoDecision::Mismatched { expected, observed } => {
                    if let Some((window, generation)) = self
                        .layout_geometry_echoes
                        .remove(&window_id)
                        .map(|echo| (echo.window, echo.generation))
                    {
                        self.report_layout_echo_mismatch(
                            window,
                            generation,
                            fact_kind(change),
                            expected,
                            observed,
                        );
                    }
                }
                super::EchoDecision::NotAnEcho => {
                    self.layout_geometry_echoes.remove(&window_id);
                }
            }
        }
        self.scheduler.mark_dirty(change.dirty_reason());
    }

    pub(crate) fn on_system_event(&mut self, event: SystemEvent) {
        match event {
            SystemEvent::ApplicationTerminated(pid) => {
                self.observer.remove_application(pid);
                self.cancel_all_pointer_interactions();
                self.clear_standin_controls();
            }
            SystemEvent::ApplicationHidden => {
                self.cancel_all_pointer_interactions();
                self.clear_standin_controls();
            }
            // The system names the new frontmost application now, but the
            // window inventory that carries `focused` is captured on a
            // background thread and may lag by over a second. Sample the two
            // cheap AX facts straight away so the backdrop and the Maximize
            // target follow the click; the dirty mark below still schedules
            // the full reconcile as the correction.
            SystemEvent::ApplicationActivated => self.adopt_focus_from_live_system_fact(),
            // The layout gate is intentionally closed during a split-handle
            // drag, so do not wait for the next reconcile to discover that the
            // drag's own Space disappeared. Read only the current display/Space
            // facts and cancel the gesture when its owner is no longer visible.
            SystemEvent::DisplaysChanged => {
                // Snapshot the Spaces that are maximizing now. The exit this
                // topology change leaves behind only covers them; a Maximize
                // the user presses later is not a member, so an older intent
                // can never cancel a newer operation (ADR-0032 constraint 2).
                self.maximize_exits.pending_spaces =
                    self.engine.maximizing_spaces().into_iter().collect();
                self.maximize_exits.reported_failures.clear();
                self.cancel_slot_drag();
                self.cancel_pointer_interactions_outside_visible_spaces();
                self.clear_standin_controls();
            }
            SystemEvent::SpaceChanged => {
                // A Space the user left ends any refused-click episode that
                // happened while looking at it: write the one aggregated
                // `Notice` now instead of waiting for another click in a new
                // Space.
                self.flush_pointer_space_refusals();
                // `AXWindows` only enumerates the active Space, so an
                // application first observed while its windows were elsewhere
                // has no window notifications. Now that its windows can be
                // listed, re-enumerate them so move/resize events resume.
                self.observer.reregister_windows();
                self.cancel_pointer_interactions_outside_visible_spaces();
                self.clear_standin_controls();
                self.confirm_fullscreen_grace_after_space_change();
                // macOS may have hidden the returned Space's overlay with its
                // previous input shape. Sync its handles and decorations now
                // instead of waiting for a reconcile that may be gated by an
                // unreadable snapshot.
                self.refresh_visible_split_handles();
                // The engine still names the Space the user left; the next
                // reconcile adopts the new one. `present_backdrop` refuses to
                // present a Space no display shows, so this call clears the
                // leaving Space instead of ordering its windows in on top of
                // the visible one (ADR-0024).
                self.present_backdrop();
            }
            _ => {}
        }
        self.scheduler.mark_dirty(event.dirty_reason());
    }

    pub(crate) fn on_stage_manager_observation(
        &mut self,
        observation: spool_domain::StageManagerObservation,
    ) {
        match observation {
            spool_domain::StageManagerObservation::Enabled(enabled) => {
                if !self.engine.set_stage_manager_enabled(enabled) {
                    return;
                }
                if enabled {
                    self.exit_maximize_in_all_spaces();
                }
                self.report_state_transition(
                    "stage manager state changed",
                    "stageManager",
                    enabled.to_string(),
                );
                self.scheduler
                    .mark_dirty(spool_domain::DirtyReason::StageManagerChanged);
                if enabled {
                    self.cancel_all_pointer_interactions();
                    self.clear_standin_controls();
                    self.interaction.clear_interaction_presentation();
                    self.standins.dismiss_all();
                    self.clear_standin_space_rebuilds();
                    self.backdrop.present(None, &[]);
                }
            }
            spool_domain::StageManagerObservation::Failed(reason) => {
                self.cancel_all_pointer_interactions();
                let mut fields = std::collections::BTreeMap::new();
                fields.insert("reason".into(), reason);
                self.diagnostics.report(spool_domain::DiagnosticEvent::new(
                    spool_domain::DiagnosticLevel::Error,
                    "stage manager state unreadable",
                    fields,
                    std::collections::BTreeMap::new(),
                ));
            }
        }
    }

    pub(crate) fn on_tick(&mut self) {
        let now = std::time::Instant::now();
        self.layout_geometry_echoes
            .retain(|_, echo| now <= echo.suppress_until);
        self.poll_session_window_set_if_due();
        // A Maximize layout pass keeps the target's stand-in for one frame.
        // Dismiss it here, before the reconcile gate: waiting for another
        // Maximize pass would leave the cover above the real window for as long
        // as the AX snapshot stays invalidated.
        self.dismiss_pending_maximize_standin();
        // Confirmation and the bounded button fallback for a dispatched control
        // action ride the engine loop, never the pointer path. Run before the
        // grace expiry so a due fallback is pressed while its action still owns
        // the window.
        self.confirm_pending_control_actions();
        self.expire_standin_control_actions();
        // The menu dwell rides this boundary instead of adding a timer. It
        // reads displays only, never Accessibility, so it is safe off the
        // pointer path.
        self.update_standin_control_menu();
        self.standins.drain_events();
        if !self.engine.effective_tiling_enabled() {
            return;
        }
        // A hover reveal waits only on its window's capability read, never on
        // the AX snapshot generation the reconcile pass is gated on. Take that
        // read here, before the gate, so pointing at a stand-in reveals its
        // cluster in this engine-loop iteration.
        self.refresh_hovered_standin_control_capabilities();
        if let Some(mark) = self.scheduler.take_for_tick() {
            self.finish_maximize_lifecycle_exits();
            if !self.desktop.prepare_window_snapshot() {
                self.adopt_focus_from_background_fact();
                self.scheduler.requeue_for_tick(mark);
                return;
            }
            self.report_state_transition(
                "engine loop reconcile",
                "reasons",
                mark.reasons()
                    .map(|reason| format!("{reason:?}"))
                    .collect::<Vec<_>>()
                    .join(","),
            );
            // Count the pass only after it ran, and only when it actually read
            // the facts it needed. A pass that could not read the display
            // inventory or a Space's membership did not reconcile anything
            // (ADR-0032 constraint 3).
            let outcome = self.sync_windows();
            self.desktop.commit_window_snapshot();
            if outcome.is_complete() {
                self.completed_reconciles += 1;
            }
        }
    }

    /// Adopt the system focus at `ApplicationActivated` time.
    ///
    /// This is the same adoption policy as the reconcile path applied to a
    /// directly-read fact. It is skipped while a gesture owns the screen or
    /// while layout is off, because the deferred reconcile adopts focus when
    /// those conditions clear.
    fn adopt_focus_from_live_system_fact(&mut self) {
        if !self.desktop_io_enabled || !self.engine.effective_tiling_enabled() {
            return;
        }
        if !self.scheduler.gates_open() {
            return;
        }
        match self.desktop.focused_window_now() {
            Ok(Some(focused)) => self.adopt_focus_fact(focused, "applicationActivated"),
            Ok(None) => self.present_backdrop(),
            // An unreadable live read keeps the previous Focus Owner; the
            // reconcile the event still schedules retries the read.
            Err(_) => {}
        }
    }

    fn adopt_focus_from_background_fact(&mut self) {
        let Some(focused) = self.desktop.recent_focused_window() else {
            return;
        };
        self.adopt_focus_fact(focused, "backgroundFact");
    }

    fn adopt_focus_fact(&mut self, focused: spool_domain::LiveWindow, source: &'static str) {
        if self.engine.is_maximizing()
            && self
                .engine
                .maximize_target()
                .is_some_and(|target| target != focused.id())
        {
            self.present_backdrop();
            return;
        }
        if let Some((suppressed_window, suppressed_pointer)) = self.suppressed_system_focus
            && suppressed_window == focused.id()
            && self
                .desktop
                .pointer_location()
                .is_ok_and(|pointer| pointer == suppressed_pointer)
        {
            // The activation was refused and the pointer has not moved, so the
            // stale system focus must not win back the Focus Owner.
            self.present_backdrop();
            return;
        }
        self.suppressed_system_focus = None;
        let floating_focused = self
            .engine
            .current_space_view()
            .is_some_and(|view| view.floating_layer().contains(focused.id()));
        if floating_focused {
            self.engine.focus_floating_window(focused.id());
            self.raise_floating_windows();
            self.present_backdrop();
            return;
        }
        if self.engine.focus_owner() == spool_domain::FocusOwner::Tiling(focused.id()) {
            self.present_backdrop();
            return;
        }
        let Some(space) = self.engine.window_space(focused.id()) else {
            return;
        };
        if !self
            .engine
            .current_space_view()
            .is_some_and(|view| view.window_chain().contains(focused.id()))
            && !self
                .engine
                .view(space)
                .is_some_and(|view| view.window_chain().contains(focused.id()))
        {
            return;
        }
        // A background focus fact may name a window in a Space the user is not
        // looking at: macOS keeps a per-Space focus memory. Adopting it would
        // point the current tree, the focus backdrop, and the handles at an
        // invisible Space, and the next `present` would bind that Space's
        // windows to the visible one. `check_and_update_focus` guards the same
        // way; this path runs while the snapshot gate is closed and must not
        // bypass it.
        match self.space_is_visible(space) {
            Some(true) => {}
            Some(false) => {
                self.report_invisible_ax_focus(space);
                return;
            }
            // An unreadable display inventory is not evidence of visibility:
            // never switch Spaces on doubt.
            None => return,
        }
        if let Ok(displays) = self.desktop.displays()
            && let Some(display) = displays.iter().find(|display| {
                display
                    .current_space
                    .is_some_and(|focused_space| focused_space == space)
            })
        {
            self.focus_display_id = Some(display.id.clone());
        }
        if self.engine.current_space() != Some(space) {
            self.engine.ensure_space(space);
            self.engine.switch_space(space);
        }
        self.report_focus_adopted(source, focused.id());
        self.engine.set_focused_window(Some(focused.id()));
        self.present_backdrop();
    }

    pub(crate) fn request_reconcile(&mut self) -> ManualReconcileOutcome {
        if self.engine.pause_reason() == Some(PauseReason::StageManager) {
            return ManualReconcileOutcome::Paused;
        }
        let outcome = self
            .scheduler
            .request_manual(self.engine.effective_tiling_enabled());
        if matches!(
            outcome,
            ManualReconcileOutcome::Ran | ManualReconcileOutcome::Queued
        ) {
            // A bounded retry stops rewriting an application-clamped window
            // until its target changes. An explicit user request must be able
            // to re-check it, exactly as ADR-0006 revision 4 required before
            // the retry limit was removed. A queued request re-arms too: the
            // pass it hands to the next engine loop is still the user asking,
            // and by then the episode would otherwise already be silent.
            self.engine.rearm_clamped_layout_windows();
        }
        if outcome == ManualReconcileOutcome::Ran {
            self.finish_maximize_lifecycle_exits();
            // A Manual Reconcile is an explicit user request, so it may wait
            // for a fresh snapshot generation again before giving up. The
            // engine loop cannot count this as an extra automatic reconcile:
            // the whole retry stays inside this one request.
            let mut sync = self.sync_windows_once();
            for _ in 1..MANUAL_RECONCILE_SYNC_ATTEMPTS {
                if sync.is_complete() {
                    break;
                }
                sync = self.sync_windows_once();
            }
            if !sync.is_complete() {
                // Still unfinished after the bounded re-read: report it as
                // retrying instead of a completed reconcile. Only a membership
                // failure schedules the engine-loop retry; a display inventory
                // failure is a stable failure the display/Space event sources
                // own, so it must not leave a membership mark behind.
                self.schedule_membership_retry(sync);
                return ManualReconcileOutcome::Retrying;
            }
            // Count only a pass that actually finished the facts it needed.
            self.completed_reconciles += 1;
        }
        outcome
    }

    /// Run the lifecycle exits a display topology change left pending, limited
    /// to the Spaces that were maximizing at that moment. A Space leaves the
    /// set only after its exit actually ran, so one Space's success cannot
    /// discard another's retry.
    fn finish_maximize_lifecycle_exits(&mut self) {
        if self.maximize_exits.pending_spaces.is_empty() {
            return;
        }
        let spaces = std::mem::take(&mut self.maximize_exits.pending_spaces);
        let mut pending = BTreeSet::new();
        for (space, attempt) in self.exit_maximize_in_spaces(spaces) {
            let MaximizeExitAttempt::Deferred(reason) = attempt else {
                continue;
            };
            pending.insert(space);
            if self.maximize_exits.reported_failures.insert(space) {
                let mut fields = BTreeMap::new();
                fields.insert("space".into(), space.0.to_string());
                fields.insert("reason".into(), reason);
                self.diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Error,
                    "maximize lifecycle exit deferred",
                    fields,
                    BTreeMap::new(),
                ));
            }
        }
        self.maximize_exits
            .reported_failures
            .retain(|space| pending.contains(space));
        self.maximize_exits.pending_spaces = pending;
    }
}

/// The fact kind that was absorbed, written to the diagnostic as-is. The echo
/// suppressor only matches `moved` and `resized` today; the other arms keep the
/// log honest if a future absorption rule widens.
fn fact_kind(change: WindowFactChange) -> &'static str {
    match change {
        WindowFactChange::Appeared(_) => "appeared",
        WindowFactChange::Moved(_) => "moved",
        WindowFactChange::Resized(_) => "resized",
        WindowFactChange::Minimized(_) => "minimized",
        WindowFactChange::Restored(_) => "restored",
        WindowFactChange::Vanished(_) => "vanished",
    }
}
