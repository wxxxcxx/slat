use super::{EngineHost, MaximizeExitAttempt};
use spool_domain::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, DisplayInfo, FrameTransition,
    ManualReconcileOutcome, PauseReason, PlannedWindowWrite, SpaceId, SystemEvent, TransitionKind,
    WindowClass, WindowFactChange, WindowId, WindowWriteError, WindowWriting,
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
        // An external fact that takes the window away wins over the animation
        // the moment it is known (ticket 06): no further frame is presented
        // and no landing is written for a window that is gone. The cover stays
        // for the reconcile convergence path to dismiss.
        match change {
            WindowFactChange::Vanished(window_id) => {
                self.cancel_transition_for_external_fact(window_id, "window vanished");
            }
            WindowFactChange::Minimized(window_id) => {
                self.cancel_transition_for_external_fact(window_id, "window minimized");
            }
            _ => {}
        }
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
                    // A tween-exempt round (ticket 02, ADR-0044 §4) absorbs
                    // without frame judgment, so the compositor read is
                    // skipped: the intermediate frame carries no evidence the
                    // decision could use, and Fix A's cross-check at expiry
                    // judges the settled frame instead.
                    let observed = if echo.exempt_tween {
                        None
                    } else {
                        echo.expected_frame
                            .and_then(|_| self.desktop.window_server_frame(window_id))
                    };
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
                            let evidence = if echo.exempt_tween {
                                "tween-in-flight"
                            } else {
                                match (echo.expected_frame, observed) {
                                    (Some(_), Some(_)) => "matched",
                                    (Some(_), None) => "unreadable",
                                    (None, _) => "expectation-missing",
                                }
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
        if let WindowFactChange::Appeared(window_id) = change {
            // A new window is visible on its application's default frame while
            // the whole-session snapshot generation republishes. Write its
            // target from a single-window read now; the mark below still
            // schedules the settled pass that confirms and corrects it.
            self.place_appeared_window(window_id);
        }
        // A window-stack fact invalidates the handle's visible difference
        // (ADR-0043 §2): the mark schedules the recompute at the next tick
        // boundary, it is never a synchronous recompute per fact.
        self.slot_handle_hover.mark_diff_dirty();
        self.scheduler.mark_dirty(change.dirty_reason());
    }

    /// Place a window that just appeared without waiting for a snapshot
    /// generation.
    ///
    /// `AXWindowCreated` invalidates the inventory generation, and republishing
    /// it costs a whole-session `AXWindows` capture that one unresponsive
    /// application can hold for over a second (measured 1.1s on the reference
    /// host). During that gap the ordinary reconcile is gated, so the window
    /// stays on its application's default frame. This path reads only the named
    /// window, decides its target from the Window Chain the Space already has,
    /// and writes the same frame the next settled pass would.
    ///
    /// Every failure returns without a write. The fact is still marked dirty,
    /// so the reconcile that follows owns the window exactly as before: this
    /// path is an optimization, never a new failure source.
    fn place_appeared_window(&mut self, window_id: WindowId) {
        if !self.desktop_io_enabled
            || !self.engine.effective_tiling_enabled()
            || !self.scheduler.gates_open()
            || self.engine.is_maximizing()
        {
            return;
        }
        let displays = match self.desktop.displays() {
            Ok(displays) if !displays.is_empty() => displays,
            // An unreadable (or empty) display inventory is a much bigger
            // problem with its own event sources; do not guess a Space here.
            _ => return,
        };
        let visible = self.visible_spaces_from(&displays);
        if visible.is_empty() {
            return;
        }
        let Some((space, display)) =
            self.appeared_window_visible_space(window_id, &displays, &visible)
        else {
            return;
        };
        // A Space the engine has not adopted yet is the first reconcile's
        // job: it builds the whole chain from the membership read, which one
        // window's facts cannot replace.
        if self.engine.tree_for_space(space).is_none() {
            return;
        }
        let read = match self.desktop.live_window_read_now(window_id) {
            Ok(Some(read)) => read,
            Ok(None) => return,
            Err(error) => {
                self.report_appeared_window_deferred(
                    window_id,
                    "facts unreadable",
                    error.to_string(),
                );
                return;
            }
        };
        // Spool's own windows never enter a chain, and a read without
        // Accessibility facts cannot be classified: the reconcile sees the
        // same facts and keeps the window out until they are readable.
        if read.live.window.pid == spool_domain::ProcessId(std::process::id() as i32)
            || !read.live.is_layout_writable()
            || !read.live.has_accessibility_facts()
        {
            return;
        }
        // Rules decide a window's class before the classifier does, and a
        // rule's floating/ignore verdict must never be pre-empted by a tiled
        // write. Evaluating them here keeps the order the reconcile uses; a
        // policy that could not answer defers the whole window to the pass.
        if !self.evaluate_appeared_window_rules(window_id, space, &read.live) {
            return;
        }
        let Some(class) =
            self.engine
                .reconcile_live_window_in_space(space, &read.live, display.visible_frame)
        else {
            return;
        };
        if class != WindowClass::Tiled {
            // A floating or ignored window owes no frame write here. The
            // classification itself is the same one the reconcile would make.
            return;
        }
        let Some(planned) = self.engine.planned_window_write(
            space,
            window_id,
            read.limits,
            read.live.frame,
            display.visible_frame,
        ) else {
            // Not in the chain, or already at the target the settled pass
            // would write: a second write here would only echo.
            return;
        };
        // Cover first, then park: the user must never see an empty Slot or the
        // real window jump across the display. This is `prepare_effect`'s order
        // for the same `SnapshotProxy` state.
        if let Some((proxy, target)) = planned.cover() {
            self.standins.present(
                window_id,
                proxy,
                spool_domain::StandInContent::Snapshot(None),
            );
            self.standins.register_snapshot(window_id, target);
        }
        // The owning process came from the same WindowServer record the read
        // used; passing it keeps the writer from enumerating the whole session
        // again just to answer "who owns this window".
        let pid = read.live.window.pid;
        let result = match planned {
            PlannedWindowWrite::Place(frame) => {
                self.writer.place_for_pid(pid, window_id, frame, false)
            }
            PlannedWindowWrite::Cover { park_at, .. } => {
                self.writer.place_for_pid(pid, window_id, park_at, false)
            }
        };
        match result {
            Ok(()) => {
                self.arm_appeared_window_echo(window_id, read.live.frame, planned.frame());
                // The application's opening animation can still be running and
                // may restore its default frame without posting a notification.
                self.appeared_write_confirmations.insert(
                    window_id,
                    super::AppearedWriteConfirmation {
                        pid,
                        space,
                        target: planned.frame(),
                        due: std::time::Instant::now() + super::APPEARED_WRITE_CONFIRM_DELAY,
                        remaining: super::APPEARED_WRITE_CONFIRM_ATTEMPTS,
                    },
                );
                self.report_appeared_window_placed(window_id, space, &display, planned);
            }
            Err(error) => {
                // The cover is already up, so a refused park must take it back
                // down: the settled pass will decide the window again.
                if planned.cover().is_some() {
                    self.standins.dismiss(window_id);
                    self.standins.unregister_snapshot(window_id);
                }
                self.report_appeared_window_deferred(window_id, "write refused", error.to_string());
            }
        }
    }

    /// Run the rule pipeline for one window before the fast path classifies it.
    ///
    /// This is the same order the reconcile uses: rules decide a class
    /// override, then the classifier reads it. A floating or ignored verdict
    /// is therefore already in force when classification runs, and this path
    /// simply owes no tiled write.
    ///
    /// Returns `false` only when the pipeline could not answer yet. With no
    /// baseline or a fact that stayed unreadable, a tiled write here could
    /// pre-empt a decision the pass still owes, so the window is left to it.
    fn evaluate_appeared_window_rules(
        &mut self,
        window_id: WindowId,
        visible_space: spool_domain::SpaceId,
        live: &spool_domain::LiveWindow,
    ) -> bool {
        // The bundled default has no rules, and the settled pass then pays no
        // extra fact read either.
        if !self.rule_set.enabled || self.rule_set.rules.is_empty() {
            return true;
        }
        // A rule may only act on windows that did not exist when the daemon
        // started, so the baseline has to be in place before one is evaluated.
        // Establishing it here is the same call the pass makes; it reads the
        // session inventory, not a snapshot generation.
        if !self.rule_baseline_ready && !self.ensure_rule_baseline() {
            return false;
        }
        // The pass evaluates the whole display; this path evaluates only the
        // window it holds. Any other window keeps its existing decision and is
        // reached by the pass, so nothing is skipped, only reordered.
        self.evaluate_rule_for_window(live, Some(visible_space));
        // An unresolved rule (a required fact unreadable) records no decision.
        // The fast path must not guess one from a write.
        self.rule_decisions.get(window_id).is_some()
    }

    /// Which Visible Space the appeared window belongs to, decided exactly like
    /// the reconcile's adoption: live `spaces_of_window` first, display
    /// geometry only when membership is unreadable.
    fn appeared_window_visible_space(
        &self,
        window_id: WindowId,
        inventory: &[DisplayInfo],
        visible: &[(SpaceId, DisplayInfo)],
    ) -> Option<(SpaceId, DisplayInfo)> {
        match self.desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) => match spool_domain::visible_space_for_window(inventory, &spaces) {
                Some(space) => visible
                    .iter()
                    .find(|(candidate, _)| *candidate == space)
                    .cloned(),
                None => {
                    // A window created on a Space no display shows is not
                    // managed now; the same notice the reconcile writes. A
                    // window on a native fullscreen Space is excluded by
                    // design (spec §6.2), so it is not diagnosed.
                    if !spaces
                        .iter()
                        .any(|space| spool_domain::space_is_fullscreen(inventory, *space))
                    {
                        self.report_invisible_space_window(window_id, &spaces);
                    }
                    None
                }
            },
            Ok(None) => self.geometry_visible_space(
                window_id,
                inventory,
                visible,
                "no Space membership reported",
            ),
            Err(error) => {
                self.geometry_visible_space(window_id, inventory, visible, &error.to_string())
            }
        }
    }

    /// The display-geometry fallback for an unreadable membership read, with
    /// the notice that says this was a fallback (ADR-0032: unreadable is not
    /// the same as nonexistent).
    fn geometry_visible_space(
        &self,
        window_id: WindowId,
        inventory: &[DisplayInfo],
        visible: &[(SpaceId, DisplayInfo)],
        reason: &str,
    ) -> Option<(SpaceId, DisplayInfo)> {
        let bounds = self.desktop.window_server_frame(window_id);
        let hint = spool_domain::geometry_hint_display(inventory, bounds)?;
        let found = visible
            .iter()
            .find(|(_, owner)| owner.id == hint.id)
            .cloned()?;
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window_id.0.to_string());
        fields.insert("reason".into(), reason.into());
        fields.insert("fallback".into(), "display geometry".into());
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            "window Space membership unreadable",
            fields,
            BTreeMap::new(),
        ));
        Some(found)
    }

    /// Suppress the write's own move/resize facts, so they do not schedule a
    /// second pass. The settled path arms the same round from its report.
    fn arm_appeared_window_echo(
        &mut self,
        window_id: WindowId,
        from: Option<spool_domain::Rect>,
        to: spool_domain::Rect,
    ) {
        let transition = FrameTransition {
            from,
            to,
            kind: TransitionKind::Instant,
        };
        let generation = self.next_layout_echo_generation();
        if let Some(echo) = super::LayoutGeometryEcho::for_transition(
            std::time::Instant::now(),
            window_id,
            generation,
            transition,
        ) {
            self.layout_geometry_echoes.insert(window_id, echo);
        }
    }

    fn report_appeared_window_placed(
        &self,
        window_id: WindowId,
        space: SpaceId,
        display: &DisplayInfo,
        planned: PlannedWindowWrite,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window_id.0.to_string());
        fields.insert("space".into(), space.0.to_string());
        fields.insert("display".into(), display.id.0.clone());
        fields.insert(
            "action".into(),
            match planned {
                PlannedWindowWrite::Place(_) => "place",
                PlannedWindowWrite::Cover { .. } => "park",
            }
            .into(),
        );
        fields.insert("frame".into(), super::describe_rect(planned.frame()));
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Debug,
            "appeared window placed before the settled pass",
            fields,
            BTreeMap::new(),
        ));
    }

    fn report_appeared_window_deferred(&self, window_id: WindowId, reason: &str, detail: String) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window_id.0.to_string());
        fields.insert("reason".into(), reason.into());
        fields.insert("detail".into(), detail);
        fields.insert("fallback".into(), "reconcile".into());
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Error,
            "appeared window fast path deferred",
            fields,
            BTreeMap::new(),
        ));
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
            // the full reconcile as the correction. Activation is also the
            // retry point for an application whose launch registration failed.
            SystemEvent::ApplicationActivated(pid) => {
                self.observe_application_event(pid);
                self.adopt_focus_from_live_system_fact();
            }
            // Attach the AX observer in the same batch that marks the launch
            // dirty: `AXWindowCreated` is what lets the first window use the
            // appeared fast path instead of waiting for the snapshot poll.
            SystemEvent::ApplicationLaunched(pid) => self.observe_application_event(pid),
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
                // The topology change also owes a rescue for the windows this
                // engine parked outside a display that may no longer exist
                // (Spec §5.2). Only the intent is recorded here: the exit
                // above moves parked windows back into their Space, so the
                // set to judge is whatever is still parked when the pass runs.
                self.parked_rescue = super::ParkedRescue {
                    pending: true,
                    reported_failure: false,
                };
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

    /// Re-assert an appeared fast-path write the application may have undone.
    ///
    /// A newly launched application runs its window-opening animation after
    /// `AXWindowCreated`. AppKit restores the animation's final (default)
    /// frame over a write issued during it, and no further AX notification
    /// follows, so the window would otherwise sit on its default frame until
    /// an unrelated event. Re-read the WindowServer frame (the compositor's
    /// truth) after the animation and write the same target once more. This
    /// never invents a new target: it only defends the one the settled pass
    /// already decided, and gives up to the reconcile after its bounded
    /// attempts.
    pub(super) fn confirm_appeared_writes(&mut self, now: std::time::Instant) {
        if !self.desktop_io_enabled
            || !self.engine.effective_tiling_enabled()
            || !self.scheduler.gates_open()
        {
            return;
        }
        let due = self
            .appeared_write_confirmations
            .iter()
            .filter(|(_, confirmation)| now >= confirmation.due)
            .map(|(window_id, _)| *window_id)
            .collect::<Vec<_>>();
        for window_id in due {
            let Some(confirmation) = self.appeared_write_confirmations.get(&window_id).copied()
            else {
                continue;
            };
            // A floating toggle, rule decision or removal makes the stored
            // tiled target stale; the reconcile owns the window from there.
            if self
                .engine
                .tree_for_space(confirmation.space)
                .is_none_or(|tree| tree.find_leaf(window_id).is_none())
            {
                self.appeared_write_confirmations.remove(&window_id);
                continue;
            }
            let Some(observed) = self.desktop.window_server_frame(window_id) else {
                // Unreadable or gone: let the settled pass read the inventory.
                self.appeared_write_confirmations.remove(&window_id);
                self.scheduler
                    .mark_dirty(spool_domain::DirtyReason::WindowAppeared);
                continue;
            };
            if super::frames_close(observed, confirmation.target) {
                self.appeared_write_confirmations.remove(&window_id);
                continue;
            }
            if confirmation.remaining == 0 {
                self.appeared_write_confirmations.remove(&window_id);
                let detail = format!(
                    "observed {:.1},{:.1} {:.1}x{:.1}",
                    observed.origin.x, observed.origin.y, observed.size.width, observed.size.height
                );
                self.report_appeared_window_deferred(window_id, "frame not retained", detail);
                self.scheduler
                    .mark_dirty(spool_domain::DirtyReason::WindowAppeared);
                continue;
            }
            match self
                .writer
                .place_for_pid(confirmation.pid, window_id, confirmation.target, false)
            {
                Ok(()) => {
                    self.arm_appeared_window_echo(window_id, Some(observed), confirmation.target);
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), window_id.0.to_string());
                    fields.insert(
                        "observed".into(),
                        format!(
                            "{:.1},{:.1} {:.1}x{:.1}",
                            observed.origin.x,
                            observed.origin.y,
                            observed.size.width,
                            observed.size.height
                        ),
                    );
                    fields.insert(
                        "target".into(),
                        format!(
                            "{:.1},{:.1} {:.1}x{:.1}",
                            confirmation.target.origin.x,
                            confirmation.target.origin.y,
                            confirmation.target.size.width,
                            confirmation.target.size.height
                        ),
                    );
                    fields.insert(
                        "remaining".into(),
                        confirmation.remaining.saturating_sub(1).to_string(),
                    );
                    self.desktop_diagnostics.report(DiagnosticEvent::new(
                        DiagnosticLevel::Debug,
                        "appeared window write re-asserted",
                        fields,
                        BTreeMap::new(),
                    ));
                    if let Some(pending) = self.appeared_write_confirmations.get_mut(&window_id) {
                        pending.remaining -= 1;
                        pending.due = now + super::APPEARED_WRITE_CONFIRM_DELAY;
                    }
                }
                Err(error) => {
                    self.appeared_write_confirmations.remove(&window_id);
                    self.report_appeared_window_deferred(
                        window_id,
                        "confirmation write refused",
                        error.to_string(),
                    );
                    self.scheduler
                        .mark_dirty(spool_domain::DirtyReason::WindowAppeared);
                }
            }
        }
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
                    // Stage Manager disables tiling: the reveal context dies
                    // with it (ADR-0043 §5).
                    self.slot_handle_hover.clear_context();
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

    /// Reports a native press that has outlived a full drag's expectation.
    ///
    /// Purely diagnostic: the state is not changed and the gate is not
    /// reopened. There is deliberately no timeout that clears the press
    /// (owner decision, item 127) — an automatic reopen mid-drag would pull
    /// the window back during a legitimate long drag. The Notice satisfies
    /// the "failure must be visible" rule while the manual reconcile RPC
    /// stays the one way to force the gate open.
    fn report_overdue_native_press(&mut self, now: std::time::Instant) {
        const NATIVE_PRESS_OVERDUE_AFTER: std::time::Duration = std::time::Duration::from_secs(10);
        let Some(press) = self.native_press else {
            return;
        };
        if self.native_press_reported_overdue {
            return;
        }
        if now.duration_since(press.started_at) < NATIVE_PRESS_OVERDUE_AFTER {
            return;
        }
        self.native_press_reported_overdue = true;
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), press.window_id.0.to_string());
        fields.insert("space".into(), press.space.0.to_string());
        fields.insert(
            "age_secs".into(),
            now.duration_since(press.started_at).as_secs().to_string(),
        );
        fields.insert(
            "remedy".into(),
            "run spool reconcile to force the gate open".into(),
        );
        self.diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            "native drag press outlives expectation",
            fields,
            BTreeMap::new(),
        ));
    }

    pub(crate) fn on_tick(&mut self) {
        let now = std::time::Instant::now();
        self.layout_geometry_echoes
            .retain(|_, echo| now <= echo.suppress_until);
        // AppKit completion callbacks land on the main run loop between
        // engine iterations; their mailbox is drained on the same boundary
        // (ADR-0014): landings serialize by completion order, and no tick
        // work exists for them anymore (ticket 04 retired the per-tick
        // presentation; ADR-0044 §2/§3).
        self.drain_transition_completions();
        // The reveal machine rides the same boundary: its debounce deadlines
        // are loop-boundary work, and the recompute triggers the window-stack
        // events marked are consumed here (ADR-0043 §2/§5).
        self.advance_slot_handle_hover(now);
        self.confirm_appeared_writes(now);
        self.poll_session_window_set_if_due();
        // A Maximize layout pass keeps the target's stand-in for one frame.
        // Settle it here from live facts, before the reconcile gate: waiting
        // for another Maximize pass would leave the cover above the real window
        // for as long as the AX snapshot stays invalidated, while hiding it
        // unconditionally would expose a hole when the window cannot be shown.
        self.settle_pending_maximize_standins();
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
            self.appeared_write_confirmations.clear();
            return;
        }
        // A hover reveal waits only on its window's capability read, never on
        // the AX snapshot generation the reconcile pass is gated on. Take that
        // read here, before the gate, so pointing at a stand-in reveals its
        // cluster in this engine-loop iteration.
        self.refresh_hovered_standin_control_capabilities();
        self.report_overdue_native_press(now);
        if let Some(mark) = self.scheduler.take_for_tick() {
            self.finish_maximize_lifecycle_exits();
            // A display change's parked rescue runs after those exits: the
            // exit rebuilds each maximizing Space from its chain, which is how
            // most parked windows come back on screen. What is left parked
            // afterwards is what the new display set has to be judged against.
            self.finish_parked_rescue();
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
            // The pass origin is the dirty mark's own mapping (item #131,
            // ADR-0042): a display topology change reflows its surviving
            // displays, a Manual Reconcile animates its corrections, and a
            // tile removal (window closed/minimized/hidden, App hidden or
            // terminated) animates the survivors into the freed space. Every
            // other reason — window moves/resizes above all — keeps the
            // instant semantics of the spec's entry matrix, so an event storm
            // never produces animation noise.
            let origin = mark.pass_origin();
            let outcome = self.sync_windows(origin);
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
            // the whole retry stays inside this one request. Ticket 05: the
            // corrections it applies animate (Q5) — visible-Space changed
            // windows ride the same timeline as a command's layout.
            let mut sync = self.sync_windows_once(spool_domain::PassOrigin::Reconcile);
            for _ in 1..MANUAL_RECONCILE_SYNC_ATTEMPTS {
                if sync.is_complete() {
                    break;
                }
                sync = self.sync_windows_once(spool_domain::PassOrigin::Reconcile);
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

    /// Re-anchor every window this engine parked outside a display that the
    /// current topology no longer has (Spec §5.2).
    ///
    /// Only the engine's own parked windows are candidates. A user window on
    /// the display that just disappeared is macOS's to move, and this pass
    /// never writes its frame (Spec §5.1). A parked window that is still
    /// outside *some* current display needs no write, so a topology change
    /// that leaves the parking edge intact writes nothing.
    ///
    /// The write is a single instant attempt through the locator the window is
    /// reachable by. Unlike restore, it runs inside a dirty tick and must not
    /// hold the loop on an AX snapshot. A refused write is diagnosed and keeps
    /// its memory entry unchanged, which is still outside every display, so
    /// the next topology change judges the same frame again. An unreadable
    /// display inventory is not "nothing to rescue": the intent stays pending
    /// and the retry is diagnosed once.
    fn finish_parked_rescue(&mut self) {
        if !self.parked_rescue.pending {
            return;
        }
        if !self.engine.effective_tiling_enabled() || !self.desktop_io_enabled {
            self.parked_rescue = super::ParkedRescue::default();
            return;
        }
        let displays = match self.desktop.displays() {
            Ok(displays) if !displays.is_empty() => displays,
            Ok(_) => {
                self.defer_parked_rescue("no display reported an inventory");
                return;
            }
            Err(error) => {
                self.defer_parked_rescue(&error.to_string());
                return;
            }
        };
        let corner = self.engine.offscreen_corner();
        for (window_id, parked, space) in self.engine.parked_frames() {
            // The owner is resolved from the window's live Spaces; an
            // unreadable membership still has the active display to fall back
            // to, which is what Spec §5.2 step 2 asks for, so it does not stop
            // the rescue.
            let spaces = match self.desktop.spaces_of_window(window_id) {
                Ok(spaces) => spaces.unwrap_or_else(|| vec![space]),
                Err(_) => vec![space],
            };
            let Some(target) =
                spool_domain::reanchored_park_frame(parked, &displays, &spaces, corner)
            else {
                continue;
            };
            match self.write_reanchored_park(window_id, target) {
                Ok(()) => {
                    self.engine.reanchor_parked_window(window_id, target);
                }
                // A refused write leaves the window outside every display, so
                // it is reported rather than dropped.
                Err(error) => {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), window_id.0.to_string());
                    fields.insert("space".into(), space.0.to_string());
                    fields.insert("target".into(), super::describe_rect(target));
                    fields.insert("reason".into(), error.to_string());
                    self.desktop_diagnostics.report(DiagnosticEvent::new(
                        DiagnosticLevel::Error,
                        "parked window rescue refused",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
        }
        self.parked_rescue = super::ParkedRescue::default();
    }

    /// Keeps the rescue pending and diagnoses the retry once per episode. No
    /// window is written from an inventory that could not be read.
    fn defer_parked_rescue(&mut self, reason: &str) {
        if self.parked_rescue.reported_failure {
            return;
        }
        self.parked_rescue.reported_failure = true;
        let mut fields = BTreeMap::new();
        fields.insert("reason".into(), reason.into());
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Error,
            "parked rescue deferred",
            fields,
            BTreeMap::new(),
        ));
    }

    /// One parked frame write. A window of a background Space is absent from
    /// `AXWindows`, so the ordinary attempt's `WindowNotFound` falls back to
    /// the bounded off-Space locator the restore path uses.
    fn write_reanchored_park(
        &self,
        window_id: WindowId,
        target: spool_domain::Rect,
    ) -> Result<(), WindowWriteError> {
        match self.writer.place_instant(window_id, target, false) {
            Ok(()) => Ok(()),
            Err(WindowWriteError::WindowNotFound(_)) => self
                .writer
                .place_off_space_instant(window_id, target, false),
            Err(error) => Err(error),
        }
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
