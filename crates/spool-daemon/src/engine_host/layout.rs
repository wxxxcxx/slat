use super::*;
use spool_domain::LayoutMemory;
use spool_domain::LogicalWindowId;

/// Arm the ADR-0044 §4 bounded compositor-check exemption for every accepted
/// animation-intent write a pass reported: the application tweens the frame
/// over its measured bound, so Fix A's cross-check waits until the window
/// expires, then judges the settled frame through the existing bounded retry.
/// The settled direct-write path and the interactive Split Handle release
/// (ADR-0044 §6) both arm their own pass clock through this one body.
pub(super) fn arm_animation_guards(
    report: &LayoutPassReport,
    memory: &mut LayoutMemory,
    pass_now: Instant,
) {
    for result in &report.window_results {
        if matches!(result.status, LayoutWindowStatus::Written(_))
            && result.transition.kind == spool_domain::TransitionKind::Animated
        {
            memory.arm_animation_guard(
                result.window_id,
                pass_now + spool_domain::LAYOUT_TRANSITION_ECHO_EXEMPTION,
            );
        }
    }
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(super) fn apply_current_layout(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        self.apply_layout_for_directed(&display, spool_domain::PassOrigin::Command);
    }

    /// The swap entry's layout pass (ADR-0044): the keyboard/container swap
    /// is the tracer entry whose yielding windows fly through the AppKit-
    /// native park path. A distinct origin keeps the swap's entry identity
    /// for the entry matrix evidence.
    pub(super) fn apply_current_layout_for_swap(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        self.apply_layout_for_directed(&display, spool_domain::PassOrigin::Swap);
    }

    /// Layer toggles reflow the Window Chain from cached facts. They must not
    /// read live window frames: one write per changed slot is enough, and the
    /// next dirty reconcile owns convergence. Background origin: a reflow's
    /// changed windows write instantly (spec's entry matrix), while windows
    /// already animating keep holding their flights.
    pub(super) fn apply_reflow_layout(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        if self.spaces.is_maximizing() {
            self.apply_maximize_layout_for(&display);
            return;
        }
        let _ = self.apply_interactive_layout_for(
            &display,
            spool_domain::PassOrigin::Background,
            &BTreeSet::new(),
        );
    }

    pub(super) fn apply_interactive_layout(&mut self) -> Option<LayoutPassReport> {
        let display = self.target_display()?;
        // The gesture's MouseUp landing is a user-driven command commit
        // (Slot Drag swap, ticket 04): its changed windows animate their
        // slide into the new slot. The Split Handle release uses its own
        // entry (`PassOrigin::SplitHandleRelease`, ADR-0044 §6) and never
        // reaches this wrapper.
        self.apply_interactive_layout_for(
            &display,
            spool_domain::PassOrigin::Command,
            &BTreeSet::new(),
        )
    }

    pub(super) fn apply_interactive_layout_for(
        &mut self,
        display: &DisplayInfo,
        origin: spool_domain::PassOrigin,
        write_through: &BTreeSet<LogicalWindowId>,
    ) -> Option<LayoutPassReport> {
        if !self.facts.effective_tiling_enabled() || !self.desktop_io_enabled {
            return None;
        }
        // ADR-0044 §6: while the Split Handle drag is live the gesture owns
        // zero-write semantics — every pass (command, window-gone refill,
        // reflow) defers, and the MouseUp release pass lands the newest tree.
        // The release pass itself is outside this gate: `end_pointer_interaction`
        // ends the drag before it lands.
        if self.split_handle_drag.is_active() {
            self.diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Notice,
                "layout pass deferred while the split handle drag is live",
                BTreeMap::new(),
                BTreeMap::new(),
            ));
            return None;
        }
        // Frame Animation (ADR-0046 §1): the innermost leg swallows an
        // `Animated` placement so the pass only decides the target; the
        // engine loop writes the frames from the report this pass returns.
        let registry_writer = registry_ports::RegistryWriter::new(&self.writer, &self.identity);
        let frame_writer = writers::FrameAnimatingWriter::new(&registry_writer);
        let interactive = InteractiveWindowWriter(&frame_writer);
        let grace = standins::ControlGraceWriter::new(&interactive, self.control_grace());
        let parked_surface = registry_ports::encoded_window_set(write_through);
        let writer = ParkedLandingWriter {
            inner: &grace,
            parked: &parked_surface,
            visible_frame: display.visible_frame,
            offscreen_corner: self.spaces.config().offscreen_corner,
        };
        let facts = spool_domain::PassFacts {
            origin,
            screen_bounds: display.visible_frame,
            offscreen_corner: self.spaces.config().offscreen_corner,
        };
        // The interactive pass runs directly against the current Known
        // Space's state, like the settled pass below (see the wiring note
        // there); no current Space is the empty report, not a skipped tail.
        let pass_now = Instant::now();
        let (report, begins) = match self.spaces.layout_pass_state(None, self.focus_owner()) {
            Some((tree, memory)) => {
                let (report, begins) = spool_domain::apply_interactive_layout_with_presentation(
                    &tree,
                    facts,
                    &writer,
                    &self.desktop_diagnostics,
                    self.standins.as_mut(),
                    memory,
                    self.presentation.as_mut(),
                    write_through,
                );
                // The same ADR-0044 §4 bounded compositor-check exemption the
                // settled direct-write path arms: an interactive animated
                // write (the Split Handle release, ADR-0044 §6) makes the
                // application tween too, so a settled pass inside the tween
                // must not judge its mid-flight WindowServer frames.
                arm_animation_guards(&report, memory, pass_now);
                (report, begins)
            }
            None => (LayoutPassReport::default(), Vec::new()),
        };
        // An animated write is a request for the engine's frame timeline, not
        // a target write; the pass registers it here. A drag-follow window is
        // written through instantly and never starts a timeline.
        let space_id = self.spaces.current_space();
        self.register_frame_animations(&report, space_id, true, write_through, pass_now);
        self.finish_layout_pass(&report, &begins, pass_now);
        #[cfg(debug_assertions)]
        self.report_probe_interactive_layout(&report, begins.len());
        self.present_current_interaction();
        Some(report)
    }

    /// Debug-only system-probe evidence: one notice per interactive layout so
    /// `RM-INPUT-002` can prove a Slot Drag commit lays out exactly once and
    /// native drags never lay out at all. `begins` counts the windows the
    /// pass handed to the park path instead of writing — with the
    /// animation on, the commit's presentation is begins, not writes.
    #[cfg(debug_assertions)]
    fn report_probe_interactive_layout(&self, report: &LayoutPassReport, begins: usize) {
        if crate::debug_seam::system_probe_window_ids().is_none() {
            return;
        }
        let written = report
            .window_results
            .iter()
            .filter(|result| matches!(result.status, LayoutWindowStatus::Written(_)))
            .count();
        let mut fields = std::collections::BTreeMap::new();
        fields.insert("written".into(), written.to_string());
        fields.insert("begins".into(), begins.to_string());
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            "probe interactive layout",
            fields,
            std::collections::BTreeMap::new(),
        ));
    }

    pub(super) fn apply_layout_for(
        &mut self,
        display: &DisplayInfo,
        origin: spool_domain::PassOrigin,
    ) {
        self.apply_layout_for_directed(display, origin);
    }

    /// The settled layout pass. `origin` reports where the pass came from:
    /// the command entries, Manual Reconcile and display reflow route their
    /// changed windows through the ADR-0044 dual path (direct write or park
    /// flight, tickets 02/04/05); every other origin (startup, event-driven
    /// reconcile, rule moves, space-switch tails) keeps the instant
    /// semantics, but still holds or re-targets a window whose flight is
    /// already running — a running animation never fights a reconcile write.
    fn apply_layout_for_directed(
        &mut self,
        display: &DisplayInfo,
        origin: spool_domain::PassOrigin,
    ) {
        if !self.facts.effective_tiling_enabled() || !self.desktop_io_enabled {
            return;
        }
        // ADR-0044 §6: same zero-write deferral as the interactive pass —
        // a command or window-gone pass issued mid-drag must not write the
        // cascade the gesture will land on MouseUp.
        if self.split_handle_drag.is_active() {
            self.diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Notice,
                "layout pass deferred while the split handle drag is live",
                BTreeMap::new(),
                BTreeMap::new(),
            ));
            return;
        }
        if self.spaces.is_maximizing() {
            self.apply_maximize_layout_for(display);
            return;
        }
        // Frame Animation (ADR-0046 §1): same innermost leg as the
        // interactive pass.
        let registry_writer = registry_ports::RegistryWriter::new(&self.writer, &self.identity);
        let frame_writer = writers::FrameAnimatingWriter::new(&registry_writer);
        let writer = standins::ControlGraceWriter::new(&frame_writer, self.control_grace());
        let registry_reader = registry_ports::RegistryReader::new(&self.desktop, &self.identity);
        let facts = spool_domain::PassFacts {
            origin,
            screen_bounds: display.visible_frame,
            offscreen_corner: self.spaces.config().offscreen_corner,
        };
        // The layout pass runs directly against the current Known Space's
        // state (ADR-0042: the daemon owns origin, writer wrapping and the
        // presentation strategy; the engine only projects the pass state).
        // No current Space is the empty report, not a skipped pass tail:
        // the post-pass tail below still runs on the empty report.
        let pass_now = Instant::now();
        let (report, begins) = match self.spaces.layout_pass_state(None, self.focus_owner()) {
            Some((tree, memory)) => {
                let (report, begins) = spool_domain::apply_settled_layout_with_transitions(
                    &tree,
                    facts,
                    &registry_reader,
                    &writer,
                    &self.desktop_diagnostics,
                    self.standins.as_mut(),
                    memory,
                    self.presentation.as_mut(),
                    pass_now,
                );
                // Ticket 02 (ADR-0044 §4): an animation-intent write arms the
                // bounded compositor-check exemption — the application tweens
                // the frame over its measured bound, so Fix A's cross-check
                // waits until the window expires, then judges the settled
                // frame through the existing bounded retry. `record_applied`
                // cleared any earlier deadline during the pass; this arms the
                // fresh one from the pass's own clock.
                arm_animation_guards(&report, memory, pass_now);
                (report, begins)
            }
            None => (LayoutPassReport::default(), Vec::new()),
        };
        // Register the frame timelines the pass's animated writes asked for.
        // No window of this pass is written through.
        let space_id = self.spaces.current_space();
        self.register_frame_animations(&report, space_id, false, &BTreeSet::new(), pass_now);
        self.finish_layout_pass(&report, &begins, pass_now);
        // The settled pass wrote (or confirmed) window geometry: both the
        // placement and the window stack the handle's visible difference is
        // derived from may have changed (ADR-0043 §2). The mark is consumed
        // at the next tick; the present below still carries the fresh
        // placement geometry either way.
        self.overlay_reveal.mark_stack_dirty();
        self.present_current_interaction();
        self.defer_layout_if_unreadable(&report);
    }

    /// A settled pass that could not read a window's facts skipped its write.
    /// That is a deferred write, not a pass without work: keep the scheduler
    /// dirty so the next reconcile retries, and remember the deferral so the
    /// command path does not report a landed layout. The retry rate is bounded
    /// by `prepare_window_snapshot` in `on_tick`, not by this mark: an
    /// unreadable window cannot make the Loop reconcile every frame.
    pub(super) fn defer_layout_if_unreadable(&mut self, report: &LayoutPassReport) {
        if report.unreadable_windows.is_empty() {
            return;
        }
        self.layout_deferred = true;
        self.scheduler
            .mark_dirty(spool_domain::DirtyReason::LayoutFactsUnreadable);
    }

    /// Whether the last command deferred a window write because its facts were
    /// unreadable. The next reconcile retries; the RPC result says so.
    pub(crate) fn layout_deferred(&self) -> bool {
        self.layout_deferred
    }
}
