use super::*;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::engine_host) struct MaximizeExitTriggers {
    /// Spaces that held transient Maximize state when the display topology
    /// changed and still owe that lifecycle exit. Snapshotting the set at the
    /// trigger keeps the intent scoped to the state it was created for: a
    /// Maximize the user enters afterwards is never a member (ADR-0032
    /// constraint 2).
    pub(in crate::engine_host) pending_spaces: BTreeSet<SpaceId>,
    /// Spaces whose deferred exit has already been diagnosed, so retrying on
    /// every dirty tick does not repeat the same event.
    pub(in crate::engine_host) reported_failures: BTreeSet<SpaceId>,
}

/// What one lifecycle exit attempt achieved for a Space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::engine_host) enum MaximizeExitAttempt {
    /// Maximize ended and its parked neighbours were restored.
    Exited,
    /// The Space no longer holds transient Maximize state; nothing to retry.
    NothingToExit,
    /// Live display facts were unreadable, so no exit plan could be built. The
    /// Space still owes an exit (ADR-0032 constraint 3).
    Deferred(String),
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(in crate::engine_host) fn apply_maximize_layout_in_space(
        &mut self,
        space: slat_domain::SpaceId,
        display: &DisplayInfo,
    ) {
        let report = self.apply_maximize_layout_deferred(space, display);
        self.launch_maximize_cover_flights(&report, std::time::Instant::now());
    }

    pub(in crate::engine_host) fn apply_maximize_layout_deferred(
        &mut self,
        space: slat_domain::SpaceId,
        display: &DisplayInfo,
    ) -> LayoutPassReport {
        self.settle_pending_maximize_standins();
        let writer =
            interactive_control_grace_writer(&self.writer, &self.identity, self.control_grace());
        let registry_reader = registry_ports::RegistryReader::new(&self.desktop, &self.identity);
        let pass_now = std::time::Instant::now();
        let report = self.spaces.apply_maximize_layout_in_space(
            space,
            display.visible_frame,
            &registry_reader,
            &writer,
            &self.desktop_diagnostics,
            &mut self.standins,
        );
        self.finish_transient_maximize_pass_deferred(space, &report, pass_now);
        self.mark_overlay_stack_dirty();
        report
    }

    /// The tail every transient maximize pass shares: record the writes it
    /// made, arm the animation bookkeeping, keep the target's cover for one
    /// frame and defer the layout when the facts were unreadable.
    ///
    /// An animated Maximize write makes the application tween the frame exactly
    /// as a settled direct write does, so it arms the same bounded
    /// compositor-check exemption (ADR-0044 §4). The pass runs outside the
    /// settled pipeline — Maximize never waits for a layout reconcile — so it
    /// arms its own exemption from its own clock.
    pub(in crate::engine_host) fn finish_transient_maximize_pass_deferred(
        &mut self,
        _space: slat_domain::SpaceId,
        report: &LayoutPassReport,
        pass_now: std::time::Instant,
    ) {
        self.arm_maximize_pass_writes(report, pass_now);
        self.enqueue_maximize_cover_flights(report);
        for window_id in &report.standin_dismissals {
            let (write, target_rect) = report
                .window_results
                .iter()
                .find(|result| result.window_id == *window_id)
                .map_or((StandInWrite::Rejected, None), |result| {
                    (
                        StandInWrite::from_layout_status(&result.status),
                        Some(result.transition.to),
                    )
                });
            self.pending_maximize_standin_settle
                .insert(*window_id, (write, target_rect));
        }
        self.defer_layout_if_unreadable(report);
    }

    pub(super) fn arm_maximize_pass_writes(
        &mut self,
        report: &LayoutPassReport,
        pass_now: std::time::Instant,
    ) {
        let writes = report
            .window_results
            .iter()
            .filter(|result| matches!(result.status, LayoutWindowStatus::Written(_)))
            .filter_map(|result| {
                self.active_surface(result.window_id)
                    .map(|surface| (surface, result.transition))
            })
            .collect::<Vec<_>>();
        self.echo_ledger.arm_pass_writes(pass_now, &writes);
        self.submit_pass_writes_for_settlement(report);
    }

    /// Enqueue the cover flights a Maximize pass handed over without starting
    /// AppKit's animation clock yet, so post-pass housekeeping (`retain`,
    /// `sync_standin_visibility`, `activate`, `present_backdrop`) finishes
    /// before `t = 0`.
    pub(in crate::engine_host) fn enqueue_maximize_cover_flights(
        &mut self,
        report: &LayoutPassReport,
    ) {
        for flight in &report.standin_cover_flights {
            self.presentation.begin_cover_flight_with_opacity(
                flight.window_id,
                flight.from,
                flight.to,
                flight.intent,
                flight.opacity,
            );
        }
        self.sync_transition_parking_suppression();
    }

    /// Hand enqueued Maximize cover flights to AppKit right before yielding to
    /// the run loop, keeping the Maximize target ordered above pushed-out
    /// siblings.
    pub(in crate::engine_host) fn launch_maximize_cover_flights(
        &mut self,
        report: &LayoutPassReport,
        pass_now: std::time::Instant,
    ) {
        self.fly_pending_stand_in_flights(pass_now);
        for flight in &report.standin_cover_flights {
            if flight.intent != slat_domain::FlightIntent::DismissParked {
                self.standins.order_in_standin(flight.window_id);
            }
        }
    }

    /// Settle every Maximize cover the last layout pass deliberately kept for
    /// one frame, from the facts that decide whether the real window is now
    /// what the user sees.
    ///
    /// Called from the engine loop before the reconcile gate, so a stand-in
    /// never outlives the frame that revealed its real window just because the
    /// AX snapshot is invalidated. A cover whose target cannot show the real
    /// window (another Space, minimized, off screen, unreadable) stays up and
    /// is retried on the next tick with the pass's newest write outcome.
    pub(in crate::engine_host) fn settle_pending_maximize_standins(&mut self) {
        let pending = std::mem::take(&mut self.pending_maximize_standin_settle);
        for (window_id, (write, target_rect)) in pending {
            if self.standins.settle_landing(window_id, write, target_rect)
                == StandInLanding::KeepShown
            {
                self.pending_maximize_standin_settle
                    .insert(window_id, (write, target_rect));
            }
        }
    }

    /// Resolve a Maximize exit into one presentation per window from engine
    /// truth alone: the Window Chain geometry plus the constraints Layout
    /// Memory already recorded. No live Accessibility fact is read, so the
    /// exit cannot block on the generation its own writes just invalidated.
    ///
    /// A frame the window's known min/max constraints cannot satisfy is
    /// resolved to its `SnapshotProxy` presentation up front. That parks the
    /// real window behind a cover before it is ever written to the target
    /// frame, instead of placing it and moving it offscreen on the next pass.
    pub(in crate::engine_host) fn maximize_exit_placements(
        &self,
        space: slat_domain::SpaceId,
        exit: &slat_domain::MaximizeExit,
        display: &DisplayInfo,
    ) -> Vec<slat_domain::MaximizeExitPlacement> {
        let memory = self.spaces.layout_memory_for_space(space);
        let tree = self.spaces.view(space).map(|view| view.spine_tree());
        let chain_ids = self
            .spaces
            .view(space)
            .map(|view| view.window_chain().window_ids())
            .unwrap_or_default();
        let input = slat_domain::MaximizeExitPlanInput {
            exit,
            screen_bounds: display.visible_frame,
            tree: tree.as_ref(),
            memory,
            target_in_space: self.spaces.contains_window_in_space(space, exit.target),
            chain_ids: &chain_ids,
        };
        slat_domain::plan_maximize_exit_placements(
            &input,
            |window_id| self.spaces.is_floating_container(window_id),
            |window_id| {
                // A sheet/dialog/panel that was never parked keeps the frame
                // the user put it in. A window that really carries an
                // offscreen park effect must come back even if its AX subrole
                // changed since.
                let passed_through = self
                    .active_surface(window_id)
                    .is_some_and(|surface| self.window_reads_as_passed_through(surface));
                passed_through && !self.spaces.parks_real_window(window_id)
            },
        )
    }

    fn window_reads_as_passed_through(&self, window_id: WindowId) -> bool {
        self.desktop
            .live_window(window_id)
            .ok()
            .flatten()
            .is_some_and(|live| {
                slat_domain::maximize_window_disposition(&live)
                    == slat_domain::MaximizeWindowDisposition::LeaveVisible
            })
    }
}
