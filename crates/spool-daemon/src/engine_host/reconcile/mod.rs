use self::manual::fact_kind;
use super::EngineDesktop;
use super::{APPEARED_WRITE_CONFIRM_DELAY, ParkedRescue, describe_rect, frames_close};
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

mod events;
mod manual;
mod tick;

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
}
