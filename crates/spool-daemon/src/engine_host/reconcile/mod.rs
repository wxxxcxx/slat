use self::manual::fact_kind;
use super::EngineDesktop;
use super::{APPEARED_WRITE_CONFIRM_DELAY, ParkedRescue, describe_rect, frames_close};
use super::{EngineHost, MaximizeExitAttempt};
use spool_domain::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, DisplayInfo, LogicalWindowId,
    ManualReconcileOutcome, PauseReason, PlannedWindowWrite, Reach, SpaceId, SystemEvent,
    TransitionKind, WindowClass, WindowFactChange, WindowId, WindowWriteError, WindowWriting,
    WriteAxes, WriteIntent, WriteKind,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

/// A Manual Reconcile makes at most this many sync attempts (the first plus
/// one re-read after an unfinished pass). Each attempt uses the existing
/// bounded snapshot wait, so the whole call stays below the CLI's RPC timeout.
const MANUAL_RECONCILE_SYNC_ATTEMPTS: usize = 2;

mod events;
mod liveness;
mod manual;
mod native_tab;
mod tick;

// The cadence is the only part of this module the engine-loop tests need;
// they assert against the same constant the poll uses rather than a copy.
#[cfg(test)]
pub(super) use liveness::LIVENESS_POLL_INTERVAL;

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn on_window_fact(&mut self, change: WindowFactChange) {
        // A retired surface is the old side of a native tab handover: any fact
        // about it belongs to the logical window that already moved on, so it
        // must never schedule a `WindowGone` eviction or reflow.
        if self.identity.is_retired_surface(change.window_id()) {
            return;
        }
        self.on_standin_control_window_fact(change);
        // An external fact that takes the window away wins over the animation
        // the moment it is known (ticket 06): no further frame is presented
        // and no landing is written for a window that is gone. The cover stays
        // for the reconcile convergence path to dismiss.
        match change {
            WindowFactChange::Vanished(window_id) => {
                if let Some(logical) = self.logical_for_surface(window_id) {
                    self.cancel_transition_for_external_fact(logical, "window vanished");
                }
                // The window is gone: its frame timeline must not write it.
                self.forget_frame_animation(window_id);
            }
            WindowFactChange::Minimized(window_id) => {
                if let Some(logical) = self.logical_for_surface(window_id) {
                    self.cancel_transition_for_external_fact(logical, "window minimized");
                }
                self.forget_frame_animation(window_id);
            }
            _ => {}
        }
        if matches!(
            change,
            WindowFactChange::Appeared(_)
                | WindowFactChange::Minimized(_)
                | WindowFactChange::Vanished(_)
        ) && (matches!(change, WindowFactChange::Appeared(_))
            || self.slot_drag.as_ref().is_some_and(|drag| {
                self.logical_for_surface(change.window_id())
                    .is_some_and(|logical| drag.tracks_window(logical))
            }))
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
            let verdict = self
                .echo_ledger
                .judge(change, now, || self.desktop.window_server_frame(window_id));
            match verdict {
                super::EchoVerdict::Absorbed { notice } => {
                    // The first absorbed fact of a suppression round is
                    // reported with the time the round has left; later facts in
                    // the same round are folded into that line so one layout
                    // pass cannot flood the log.
                    if let Some(absorption) = notice {
                        self.report_layout_echo_absorbed(
                            absorption.window,
                            absorption.generation,
                            fact_kind(change),
                            absorption.evidence,
                            absorption.suppression_remaining,
                        );
                    }
                    return;
                }
                super::EchoVerdict::Mismatched {
                    window,
                    generation,
                    expected,
                    observed,
                } => {
                    self.report_layout_echo_mismatch(
                        window,
                        generation,
                        fact_kind(change),
                        expected,
                        observed,
                    );
                }
                super::EchoVerdict::NotAnEcho => {}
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
        // boundary, it is never a synchronous recompute per fact. The Split
        // Divider reads the same stack for its occluder list.
        self.overlay_reveal.mark_stack_dirty();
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
            || !self.facts.effective_tiling_enabled()
            || !self.scheduler.gates_open()
            || self.spaces.is_maximizing()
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
        if self.spaces.tree_for_space(space).is_none() {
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
        if self.try_rebind_appeared_tab_surface(&read, space, display.visible_frame, window_id) {
            return;
        }
        let logical = self.resolve_surface(window_id, read.live.window.pid);
        self.identity
            .update_tab_group_hash(logical, read.live.tab_group_hash);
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
        if !self.evaluate_appeared_window_rules(logical, space, &read.live) {
            return;
        }
        let focus = self.focus_owner();
        let Some(encoded) = self.encoded_live_window(&read.live) else {
            return;
        };
        let Some(class) = self.spaces.reconcile_live_window_in_space(
            space,
            &encoded,
            display.visible_frame,
            focus,
        ) else {
            return;
        };
        if class != WindowClass::Tiled {
            // A floating or ignored window owes no frame write here. The
            // classification itself is the same one the reconcile would make.
            return;
        }
        let Some(planned) = self.spaces.planned_window_write(
            space,
            logical,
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
            self.standins
                .present(logical, proxy, spool_domain::StandInContent::Snapshot(None));
            self.standins.register_snapshot(logical, target);
        }
        // The owning process came from the same WindowServer record the read
        // used; passing it keeps the writer from enumerating the whole session
        // again just to answer "who owns this window".
        let pid = read.live.window.pid;
        let result = match planned {
            PlannedWindowWrite::Place(frame) => self.writer.write(
                window_id,
                WriteIntent {
                    frame,
                    kind: WriteKind::Place {
                        transition: TransitionKind::Instant,
                        reach: Reach::Visible,
                        clamping: false,
                        pid: Some(pid),
                        interactive: false,
                        axes: WriteAxes::Full,
                    },
                },
            ),
            PlannedWindowWrite::Cover { park_at, .. } => {
                self.writer.write(window_id, WriteIntent::park(park_at))
            }
        };
        match result {
            Ok(()) => {
                self.echo_ledger.arm_appeared_window(
                    std::time::Instant::now(),
                    window_id,
                    read.live.frame,
                    planned.frame(),
                );
                // The application's opening animation can still be running and
                // may restore its default frame without posting a notification.
                self.appeared_write_confirmations.insert(
                    window_id,
                    super::AppearedWriteConfirmation {
                        pid,
                        space,
                        target: planned.frame(),
                        is_park: planned.cover().is_some(),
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
                    self.standins.dismiss(logical);
                    self.standins.unregister_snapshot(logical);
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
        logical: LogicalWindowId,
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
        if !self.rule_ledgers.baseline_ready() && !self.ensure_rule_baseline() {
            return false;
        }
        // The pass evaluates the whole display; this path evaluates only the
        // window it holds. Any other window keeps its existing decision and is
        // reached by the pass, so nothing is skipped, only reordered.
        self.evaluate_rule_for_window(live, Some(visible_space));
        // An unresolved rule (a required fact unreadable) records no decision.
        // The fast path must not guess one from a write.
        self.rule_ledgers.decisions.get(logical).is_some()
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
}
