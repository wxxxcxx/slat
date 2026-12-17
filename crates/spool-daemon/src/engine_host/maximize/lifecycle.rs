use super::layout::arm_animation_guards;
use super::*;
use crate::identity_bridge::{
    legacy_logical_to_surface, legacy_surface_to_logical, surface_pass_writes,
};
use spool_domain::{FrameTransition, TransitionKind};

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
    /// One transient maximize pass over the current Known Space.
    pub(in crate::engine_host) fn apply_maximize_layout_for(&mut self, display: &DisplayInfo) {
        let Some(space) = self.spaces.current_space() else {
            return;
        };
        self.apply_maximize_layout_in_space(space, display);
    }

    /// One transient maximize pass over a named Known Space. Monocle evaluates
    /// the Space a display shows, so the pass is addressed by Space rather than
    /// by whatever the engine last adopted.
    pub(in crate::engine_host) fn apply_maximize_layout_in_space(
        &mut self,
        space: spool_domain::SpaceId,
        display: &DisplayInfo,
    ) {
        self.settle_pending_maximize_standins();
        let frame_writer = writers::FrameAnimatingWriter::new(&self.writer);
        let writer = InteractiveWindowWriter(&frame_writer);
        let writer = standins::ControlGraceWriter::new(&writer, self.control_grace());
        let pass_now = std::time::Instant::now();
        let report = self.spaces.apply_maximize_layout_in_space(
            space,
            display.visible_frame,
            &self.desktop,
            &writer,
            &self.desktop_diagnostics,
            self.standins.as_mut(),
        );
        self.finish_transient_maximize_pass(space, &report, pass_now);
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
    pub(in crate::engine_host) fn finish_transient_maximize_pass(
        &mut self,
        space: spool_domain::SpaceId,
        report: &LayoutPassReport,
        pass_now: std::time::Instant,
    ) {
        let writes = report
            .window_results
            .iter()
            .filter(|result| matches!(result.status, LayoutWindowStatus::Written(_)))
            .map(|result| (result.window_id, result.transition))
            .collect::<Vec<_>>();
        self.echo_ledger
            .arm_pass_writes(pass_now, &surface_pass_writes(&writes));
        if let Some(memory) = self.spaces.layout_memory_mut_for_space(Some(space)) {
            arm_animation_guards(report, memory, pass_now);
        }
        // An animated Maximize write starts a frame timeline for the engine
        // loop to drive.
        self.register_frame_animations(report, Some(space), false, &BTreeSet::new(), pass_now);
        // A covered target's visible motion belongs to its cover (Item #167):
        // the cover flies on the engine timeline, and its endpoint either
        // writes the real window onto that frame or leaves the cover up as a
        // resident proxy.
        self.start_maximize_cover_flights(report, pass_now);
        // The target's cover is retained for one frame so its real window can
        // accept the new geometry without exposing the desktop. The engine
        // loop owns that settlement (see `settle_pending_maximize_standins`);
        // waiting for the next Maximize layout pass would keep the cover up for
        // as long as the AX snapshot stays unreadable.
        for window_id in &report.standin_dismissals {
            let write = report
                .window_results
                .iter()
                .find(|result| result.window_id == *window_id)
                .map_or(StandInWrite::Rejected, |result| {
                    StandInWrite::from_layout_status(&result.status)
                });
            self.pending_maximize_standin_settle
                .insert(legacy_logical_to_surface(*window_id), write);
        }
        self.defer_layout_if_unreadable(report);
    }

    /// Start the cover timelines a Maximize pass handed over (Item #167).
    ///
    /// The cover carries the visible motion. A flight that ends by switching
    /// identity queues its endpoint in `pending_maximize_cover_landings`, so
    /// the timeline's completion writes the real window onto the frame the
    /// cover already occupies. A cover-only flight (an exit whose restored
    /// frame cannot hold the real window) has no endpoint to land: the cover
    /// simply stops there as the resident Snapshot Proxy.
    pub(in crate::engine_host) fn start_maximize_cover_flights(
        &mut self,
        report: &LayoutPassReport,
        pass_now: std::time::Instant,
    ) {
        for flight in &report.standin_cover_flights {
            self.start_stand_in_frame_animation(
                legacy_logical_to_surface(flight.window_id),
                flight.from,
                flight.to,
                pass_now,
            );
            if flight.lands_real_window {
                self.pending_maximize_cover_landings
                    .insert(legacy_logical_to_surface(flight.window_id), flight.to);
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
        for (window_id, write) in pending {
            if EngineStandIns::settle(self.standins.as_mut(), window_id, write)
                == StandInLanding::KeepShown
            {
                self.pending_maximize_standin_settle
                    .insert(window_id, write);
            }
        }
    }

    /// The endpoint of a Maximize cover flight (Item #167): the cover has
    /// reached the Maximize target, so the real window behind it is written
    /// onto that frame through the same two-leg landing every covered flight
    /// uses, and the cover leaves once the write is accepted. A refusal keeps
    /// the cover where it is and leaves the convergence to reconcile, exactly
    /// like a refused transition landing (ADR-0032).
    pub(in crate::engine_host) fn land_maximize_cover_flight(&mut self, window_id: WindowId) {
        let Some(target) = self.pending_maximize_cover_landings.remove(&window_id) else {
            return;
        };
        let Some(display) = self.target_display() else {
            self.report_transition_diagnostic(
                "maximize cover flight landing deferred: no readable display",
                vec![legacy_surface_to_logical(window_id)],
            );
            return;
        };
        let Some(space) = self
            .spaces
            .window_space(legacy_surface_to_logical(window_id))
        else {
            self.report_transition_diagnostic(
                "maximize cover flight landing deferred: window left every known Space",
                vec![legacy_surface_to_logical(window_id)],
            );
            return;
        };
        let offscreen_corner = self.spaces.config().offscreen_corner;
        let landed = self.spaces.land_transition_window(
            space,
            legacy_surface_to_logical(window_id),
            target,
            display.visible_frame,
            offscreen_corner,
            &self.writer,
            &self.desktop_diagnostics,
            self.standins.as_mut(),
        );
        if landed {
            // The landing wrote outside a layout pass, so no pass arms its
            // echo rounds: arm them here with the frame the write asked for.
            self.echo_ledger.arm_pass_writes(
                std::time::Instant::now(),
                &[(
                    window_id,
                    FrameTransition {
                        from: Some(target),
                        to: target,
                        kind: TransitionKind::Instant,
                    },
                )],
            );
            self.report_transition_diagnostic(
                "maximize cover flight landed",
                vec![legacy_surface_to_logical(window_id)],
            );
        } else {
            self.report_transition_diagnostic(
                "maximize cover flight landing retained until reconcile converges",
                vec![legacy_surface_to_logical(window_id)],
            );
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
        space: spool_domain::SpaceId,
        exit: &spool_domain::MaximizeExit,
        display: &DisplayInfo,
    ) -> Vec<spool_domain::MaximizeExitPlacement> {
        let memory = self.spaces.layout_memory_for_space(space);
        let tree = self.spaces.view(space).map(|view| view.spine_tree());
        let layouts = tree
            .as_ref()
            .map(|tree| tree.compute_layout(display.visible_frame));
        let config = tree
            .as_ref()
            .map(|tree| tree.config.clone())
            .unwrap_or_default();

        // Evaluate a tiled window against its slot with the constraints known
        // before Maximize began. Unknown constraints stay unconstrained: exit
        // must not invent a proxy from a frame it has not read.
        let tiled_state = |window_id: WindowId| -> Option<spool_domain::WindowTileState> {
            let tree = tree.as_ref()?;
            let layouts = layouts.as_ref()?;
            let (node_id, _) = tree.find_leaf(legacy_surface_to_logical(window_id))?;
            let container = layouts.get(&node_id).copied()?;
            let limits = memory
                .and_then(|memory| memory.known_limits(legacy_surface_to_logical(window_id)))
                .unwrap_or_else(spool_domain::WindowLimits::unconstrained);
            Some(spool_domain::evaluate_window_state_with_frame(
                limits,
                None,
                container,
                display.visible_frame,
                &config,
            ))
        };
        let resolve_tiled =
            |window_id: WindowId, recorded: Option<WindowTileState>, fallback: Rect| {
                // Known constraints decide the presentation outright. Only an
                // unknown constraint set falls back to the recorded proxy: it
                // must not expose a window that was parked because it did not
                // fit, when the exit cannot prove that it now does.
                let constraints_known = memory
                    .and_then(|memory| memory.known_limits(legacy_surface_to_logical(window_id)))
                    .is_some_and(|limits| {
                        limits.min_width_known
                            && limits.min_height_known
                            && limits.max_width_known
                            && limits.max_height_known
                    });
                let recorded_proxy =
                    recorded.filter(|state| matches!(state, WindowTileState::SnapshotProxy { .. }));
                match tiled_state(window_id) {
                    Some(state) if constraints_known => state,
                    Some(state) => recorded_proxy.unwrap_or(state),
                    None => recorded_proxy.unwrap_or(WindowTileState::Normal { frame: fallback }),
                }
            };

        let target_state = match exit.layer {
            MaximizeLayer::Tiling => resolve_tiled(
                legacy_logical_to_surface(exit.target),
                exit.target_return_state.clone(),
                exit.target_return_frame,
            ),
            MaximizeLayer::Floating => {
                exit.target_return_state
                    .clone()
                    .unwrap_or(WindowTileState::Normal {
                        frame: exit.target_return_frame,
                    })
            }
        };

        let mut placements = vec![spool_domain::MaximizeExitPlacement {
            window_id: exit.target,
            state: target_state,
        }];
        for (window_id, frame) in &exit.parked_return_frames {
            if *window_id == exit.target {
                continue;
            }
            // A sheet/dialog/panel that was never parked keeps the frame the
            // user put it in. But a window that really carries an offscreen
            // park effect must come back even if its AX subrole has changed
            // since, otherwise exit would leave it hidden offscreen.
            if self.window_reads_as_passed_through(legacy_logical_to_surface(*window_id))
                && !self.spaces.parks_real_window(*window_id)
            {
                continue;
            }
            let recorded = exit.parked_return_states.get(window_id).cloned();
            let state = if self.spaces.is_floating_container(*window_id) {
                // A Floating Layer window never runs the tiled pass, so the
                // only state Layout Memory can hold for it is the Maximize
                // write itself. Its restore frame is the one the record kept.
                WindowTileState::Normal { frame: *frame }
            } else {
                resolve_tiled(legacy_logical_to_surface(*window_id), recorded, *frame)
            };
            placements.push(spool_domain::MaximizeExitPlacement {
                window_id: *window_id,
                state,
            });
        }
        placements
    }

    fn window_reads_as_passed_through(&self, window_id: WindowId) -> bool {
        self.desktop
            .live_window(window_id)
            .ok()
            .flatten()
            .is_some_and(|live| {
                spool_domain::maximize_window_disposition(&live)
                    == spool_domain::MaximizeWindowDisposition::LeaveVisible
            })
    }
}
