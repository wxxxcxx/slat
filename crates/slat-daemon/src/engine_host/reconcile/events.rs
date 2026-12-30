use super::*;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn on_system_event(&mut self, event: SystemEvent) {
        match event {
            SystemEvent::ApplicationTerminated(pid) => {
                self.observer.remove_application(pid);
                self.cancel_all_pointer_interactions();
                self.clear_standin_controls();
                // Which windows survived is unknown until the next
                // inventory: no window may receive a per-frame write in the
                // meantime.
                self.cancel_frame_animations("application terminated");
            }
            SystemEvent::ApplicationHidden => {
                self.cancel_all_pointer_interactions();
                self.clear_standin_controls();
                self.cancel_frame_animations("application hidden");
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
                self.poll_geometry_diff_now();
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
                    self.spaces.maximizing_spaces().into_iter().collect();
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
                // The display topology changed: every leg's Space and frame
                // are re-judged by the reflow that follows (Item #145
                // ticket 2).
                self.cancel_frame_animations("displays changed");
            }
            SystemEvent::SpaceSurfaceJoined { space, surface } => {
                self.observe_space_surface_event(true, space, surface, Instant::now());
                return;
            }
            SystemEvent::SpaceSurfaceLeft { space, surface } => {
                self.observe_space_surface_event(false, space, surface, Instant::now());
                return;
            }
            SystemEvent::SpaceChanged => {
                self.handover_tracker.note_space_switch(Instant::now());
                // The Space Toast goes out first: it needs only the display
                // inventory, never the AX window snapshot, the layout sync or
                // the settling/dragging gates the work below waits on. That
                // is what makes a native gesture's hint keep up with the
                // transition (`.scratch/toast-window/spec.md`).
                self.present_space_toast_on_space_changed();
                // A landing is the moment the live focus fact is re-judged for
                // the ring; the tick never reads focus.
                self.replay_focus_after_space_change();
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
                // A frame timeline belongs to a Space the user can see; one
                // whose Space was left is dropped.
                self.cancel_frame_animations_outside_visible_spaces();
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
                // Stand-in proxies are `Transient | IgnoresCycle` too: raise
                // the visible Space's already-shown covers now instead of
                // waiting for the snapshot gate and a fresh capture.
                self.order_in_visible_standins();
                self.poll_geometry_diff_now();
            }
            // One App-internal window switch reports this event without an
            // application activation. The ring is played here, before the
            // reconcile, so the glow follows the user's click rather than the
            // next dirty tick; the mark below still schedules the reconcile
            // that adopts the new focus.
            SystemEvent::FocusChanged(focused) => self.on_focus_changed(focused),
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
    pub(in crate::engine_host) fn confirm_appeared_writes(&mut self, now: std::time::Instant) {
        if !self.desktop_io_enabled
            || !self.facts.effective_tiling_enabled()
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
            let in_tree = self
                .logical_for_surface(window_id)
                .and_then(|logical| {
                    self.spaces
                        .tree_for_space(confirmation.space)
                        .map(|tree| tree.find_leaf(logical).is_some())
                })
                .unwrap_or(false);
            if !in_tree {
                self.appeared_write_confirmations.remove(&window_id);
                continue;
            }
            let Some(observed) = self.desktop.window_server_frame(window_id) else {
                // Unreadable or gone: let the settled pass read the inventory.
                self.appeared_write_confirmations.remove(&window_id);
                self.scheduler
                    .mark_dirty(slat_domain::DirtyReason::WindowAppeared);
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
                    .mark_dirty(slat_domain::DirtyReason::WindowAppeared);
                continue;
            }
            let intent = if confirmation.is_park {
                WriteIntent::park(confirmation.target)
            } else {
                WriteIntent {
                    frame: confirmation.target,
                    kind: WriteKind::Place {
                        reach: Reach::Visible,
                        clamping: false,
                        pid: Some(confirmation.pid),
                        interactive: false,
                        axes: WriteAxes::Full,
                    },
                }
            };
            match self.writer.write(window_id, intent) {
                Ok(()) => {
                    self.echo_ledger.arm_appeared_window(
                        std::time::Instant::now(),
                        window_id,
                        Some(observed),
                        confirmation.target,
                    );
                    let kind = if confirmation.is_park {
                        super::super::desired::DesiredWindowKind::Parked
                    } else {
                        super::super::desired::DesiredWindowKind::Tiled
                    };
                    self.submit_desired_writes(&[(
                        window_id,
                        Some(observed),
                        confirmation.target,
                        kind,
                        false,
                    )]);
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
                        .mark_dirty(slat_domain::DirtyReason::WindowAppeared);
                }
            }
        }
    }

    pub(crate) fn on_stage_manager_observation(
        &mut self,
        observation: slat_domain::StageManagerObservation,
    ) {
        match observation {
            slat_domain::StageManagerObservation::Enabled(enabled) => {
                if !self.facts.set_stage_manager_enabled(enabled) {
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
                    .mark_dirty(slat_domain::DirtyReason::StageManagerChanged);
                if enabled {
                    self.clear_tiling_presentation();
                    // The pause cleared the transient presentation; the reason
                    // line follows it so the user learns where the pause came
                    // from. Resuming draws nothing: the spec names no copy for
                    // it and tiling simply continues.
                    self.announce_stage_manager_pause();
                }
            }
            slat_domain::StageManagerObservation::Failed(reason) => {
                self.cancel_all_pointer_interactions();
                let mut fields = std::collections::BTreeMap::new();
                fields.insert("reason".into(), reason);
                self.diagnostics.report(slat_domain::DiagnosticEvent::new(
                    slat_domain::DiagnosticLevel::Error,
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
    pub(super) fn report_overdue_native_press(&mut self, now: std::time::Instant) {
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
            "run slat reconcile to force the gate open".into(),
        );
        self.diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            "native drag press outlives expectation",
            fields,
            BTreeMap::new(),
        ));
    }
}
