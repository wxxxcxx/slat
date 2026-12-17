use super::*;
use crate::identity_bridge::legacy_logical_to_surface;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn request_reconcile(&mut self) -> ManualReconcileOutcome {
        if self.facts.pause_reason() == Some(PauseReason::StageManager) {
            return ManualReconcileOutcome::Paused;
        }
        let outcome = self
            .scheduler
            .request_manual(self.facts.effective_tiling_enabled());
        if matches!(
            outcome,
            ManualReconcileOutcome::Ran | ManualReconcileOutcome::Queued
        ) {
            // A Manual Reconcile re-judges every window from live facts, so
            // any frame timeline an earlier animated write started is
            // superseded; the pass it runs registers its own.
            self.cancel_frame_animations("manual reconcile");
            // A bounded retry stops rewriting an application-clamped window
            // until its target changes. An explicit user request must be able
            // to re-check it, exactly as ADR-0006 revision 4 required before
            // the retry limit was removed. A queued request re-arms too: the
            // pass it hands to the next engine loop is still the user asking,
            // and by then the episode would otherwise already be silent.
            self.spaces.rearm_clamped_layout_windows();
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
            // A completed manual pass read a published snapshot, so the engine
            // loop's run of gate deferrals is over: the next one starts its
            // first-deferral report again instead of resuming at 60.
            self.snapshot_gate_deferrals = 0;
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
    pub(super) fn finish_parked_rescue(&mut self) {
        if !self.parked_rescue.pending {
            return;
        }
        if !self.facts.effective_tiling_enabled() || !self.desktop_io_enabled {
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
        let corner = self.spaces.config().offscreen_corner;
        for (window_id, parked, space) in self.spaces.parked_frames() {
            // The owner is resolved from the window's live Spaces; an
            // unreadable membership still has the active display to fall back
            // to, which is what Spec §5.2 step 2 asks for, so it does not stop
            // the rescue.
            let spaces = match self
                .desktop
                .spaces_of_window(legacy_logical_to_surface(window_id))
            {
                Ok(spaces) => spaces.unwrap_or_else(|| vec![space]),
                Err(_) => vec![space],
            };
            let Some(target) =
                spool_domain::reanchored_park_frame(parked, &displays, &spaces, corner)
            else {
                continue;
            };
            match self.write_reanchored_park(legacy_logical_to_surface(window_id), target) {
                Ok(()) => {
                    self.spaces.reanchor_parked_window(window_id, target);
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
    pub(super) fn defer_parked_rescue(&mut self, reason: &str) {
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
        match self.writer.write(
            window_id,
            WriteIntent {
                frame: target,
                kind: WriteKind::Place {
                    transition: TransitionKind::Instant,
                    reach: Reach::Visible,
                    clamping: false,
                    pid: None,
                    interactive: false,
                    axes: WriteAxes::Full,
                },
            },
        ) {
            Ok(()) => Ok(()),
            Err(WindowWriteError::WindowNotFound(_)) => self.writer.write(
                window_id,
                WriteIntent {
                    frame: target,
                    kind: WriteKind::Place {
                        transition: TransitionKind::Instant,
                        reach: Reach::OffSpace,
                        clamping: false,
                        pid: None,
                        interactive: false,
                        axes: WriteAxes::Full,
                    },
                },
            ),
            Err(error) => Err(error),
        }
    }

    /// Run the lifecycle exits a display topology change left pending, limited
    /// to the Spaces that were maximizing at that moment. A Space leaves the
    /// set only after its exit actually ran, so one Space's success cannot
    /// discard another's retry.
    pub(super) fn finish_maximize_lifecycle_exits(&mut self) {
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
pub(super) fn fact_kind(change: WindowFactChange) -> &'static str {
    match change {
        WindowFactChange::Appeared(_) => "appeared",
        WindowFactChange::Moved(_) => "moved",
        WindowFactChange::Resized(_) => "resized",
        WindowFactChange::Minimized(_) => "minimized",
        WindowFactChange::Restored(_) => "restored",
        WindowFactChange::Vanished(_) => "vanished",
    }
}
