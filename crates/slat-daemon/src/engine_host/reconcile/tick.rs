use super::*;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    pub(in crate::engine_host) fn is_vanished_surface(
        &self,
        surface: slat_platform_api::legacy::SurfaceId,
    ) -> bool {
        self.vanished_surfaces.contains_key(&surface)
    }

    #[cfg(test)]
    pub(crate) fn on_tick(&mut self) {
        self.on_tick_at(Instant::now());
    }

    /// One engine tick with the caller-injected `now`. The same-frame order is
    /// `observe -> core orchestration -> converge`: phase one samples platform
    /// observation, the legacy reconcile pass runs the core/world-facts step,
    /// and phase two advances the engine ledger/confirmation and calls
    /// `platform.advance(now)`.
    pub(crate) fn on_tick_at(&mut self, now: Instant) {
        let _observation = self.engine.observe(now);
        self.record_engine_settlements();
        self.tick_inner(now);
        let desired = self.derive_desired_state();
        let report = self.engine.converge(now, &desired);
        self.converged = report.converged;
        self.clear_desired_write_legs();
        // Full presentation derivation rides every tick: the daemon keeps no
        // presentation cache, and the implementation package diffs the full
        // state internally.
        self.sync_presentation_state(now);
    }

    fn tick_inner(&mut self, now: Instant) {
        self.identity
            .purge_expired_retired(now, RETIRED_SURFACE_TTL);
        self.vanished_surfaces
            .retain(|_, at| now.saturating_duration_since(*at) < VANISHED_SURFACE_TTL);
        self.advance_floating_settle(now);
        let expired_leaves = self.handover_tracker.drain_expired_leaves(now);
        if expired_leaves.into_iter().any(|(space, surface)| {
            !self.identity.is_retired_surface(surface)
                && self
                    .logical_for_surface(surface)
                    .is_some_and(|logical| self.spaces.window_space(logical) == Some(space))
        }) {
            self.scheduler
                .mark_dirty(slat_engine::DirtyReason::WindowVanished);
        }
        // AppKit completion callbacks land on the main run loop between
        // engine iterations; their mailbox is drained on the same boundary
        // (ADR-0014): landings serialize by completion order, and no tick
        // work exists for them anymore (ticket 04 retired the per-tick
        // presentation; ADR-0044 §2/§3).
        self.drain_transition_completions();
        // Both Overlay members' debounce deadlines and the one shared
        // window-stack recompute ride this boundary (ADR-0043 §2/§5,
        // `.scratch/split-divider/spec.md`); one `now` serves both.
        self.advance_overlay_reveal(now);
        self.confirm_appeared_writes(now);
        let animating_standins = self.has_active_stand_in_flights();
        if !animating_standins {
            self.poll_session_window_set_if_due_at(now);
        }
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
        self.confirm_pending_control_actions_at(now);
        self.expire_standin_control_actions_at(now);
        self.standins.refresh_snapshots_if_due(now);
        self.standins.advance(now);
        self.standins.drain_events();
        if !self.facts.effective_tiling_enabled() {
            self.appeared_write_confirmations.clear();
            self.vanished_surfaces.clear();
            let release_windows = self.presentation.release_proxy_windows();
            if release_windows.is_empty() {
                self.cancel_frame_animations("tiling disabled");
            } else {
                self.retain_frame_animations_for_kept_windows(&release_windows);
                self.advance_frame_animations(now);
                self.drain_transition_completions();
            }
            return;
        }
        // The frame timelines of animated writes advance on this boundary:
        // the engine writes the interpolated frames itself. The animator waits
        // only on its own clock and a cheap WindowServer read, never on the AX
        // snapshot generation the reconcile below is gated on.
        self.advance_frame_animations(now);
        // The landing due at the timeline's endpoint is written in this same
        // tick (Item #167): a covered window's real placement and the cover's
        // last frame are one motion, so the engine must not leave the cover
        // sitting on its target until the next boundary. This drain keeps the
        // queue's rule — one landing per boundary — and the tick simply has a
        // second boundary after the frames it wrote.
        self.drain_transition_completions();
        // A tween exemption that outlived its deadline asks this tick for one
        // settle check (Item #145 ticket 3, ADR-0044 Amendment 6): the mark
        if !self.has_active_stand_in_flights() {
            self.poll_window_liveness_if_due(now);
            self.refresh_hovered_standin_control_capabilities();
        }
        self.report_overdue_native_press(now);
        // Background worker results land before dispatch: hydration only
        // mutates in-memory state and pre-layout settle checks use reported
        // compositor frames, never the main thread's blocking AX paths.
        self.drain_background_space_events(now);
        // Background Space AX hydration is bounded and yields to any live
        // foreground transition or drag; it never mutates current_space().
        self.drain_background_space_discovery(now);
        // Background UserDesktop Spaces are pre-laid out instantly after
        // hydration, one Space per tick, still yielding to the foreground.
        self.drain_background_space_layout_at(now);
        if let Some(mark) = self.scheduler.take_for_tick() {
            // Yield the main thread to active AppKit stand-in animations when
            // only non-structural geometry/focus reasons arrived, so AX
            // snapshot recapture does not stutter the 250ms flight. Structural
            // events (Space/display/window open/close) still reconcile
            // immediately.
            let defer_for_flight = self.has_active_stand_in_flights()
                && mark.reasons().all(|reason| {
                    matches!(
                        reason,
                        slat_engine::DirtyReason::WindowMoved
                            | slat_engine::DirtyReason::WindowResized
                            | slat_engine::DirtyReason::LayoutFactsUnreadable
                    )
                });
            if defer_for_flight {
                self.scheduler.requeue_for_tick(mark);
                return;
            }
            self.finish_maximize_lifecycle_exits();
            // A display change's parked rescue runs after those exits: the
            // exit rebuilds each maximizing Space from its chain, which is how
            // most parked windows come back on screen. What is left parked
            // afterwards is what the new display set has to be judged against.
            self.finish_parked_rescue();
            if self.can_short_circuit_geometry_reconcile(&mark) {
                self.snapshot_gate_deferrals = 0;
                self.shadow_stats.fast_path_skips =
                    self.shadow_stats.fast_path_skips.saturating_add(1);
                return;
            }
            if !self.desktop.prepare_window_snapshot() {
                self.adopt_focus_from_background_fact();
                self.scheduler.requeue_for_tick(mark);
                self.note_snapshot_gate_deferral();
                return;
            }
            self.snapshot_gate_deferrals = 0;
            self.apply_world_facts_at_snapshot_gate();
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
            // The pass above is the moment the engine adopted the Space the
            // daemon starts on. Startup is not a switch: seed the Space-Switch
            // edge silently so the first real switch is still a landing
            // (`.scratch/toast-window/spec.md`). The Toast itself is drawn at
            // the two event entry points, never here.
            self.seed_space_toast_if_uninitialized();
            // Maximize's remaining triggers (a Space change, a vanished target,
            // a new window and a display topology change) all converge
            // here, after the pass adopted the Space and its facts. A
            // nonstandard focus, another Space's window or an unreadable fact
            // decides `Keep`, so this costs no write in the steady state.
            self.exit_maximize_for_changed_windows();
            self.evaluate_maximize_for_current_space();
            if outcome.is_complete() {
                self.completed_reconciles += 1;
            }
        }
    }

    /// How often a run of gate deferrals repeats its line: the first miss and
    /// every this many after it. A generation that keeps being invalidated
    /// leaves a bounded trace instead of either silence or a line per tick.
    const SNAPSHOT_GATE_DEFERRAL_REPORT_EVERY: u32 = 60;

    /// Count one reconcile pass that deferred at the snapshot gate and report
    /// the first deferral plus every [`Self::SNAPSHOT_GATE_DEFERRAL_REPORT_EVERY`]th.
    fn note_snapshot_gate_deferral(&mut self) {
        self.snapshot_gate_deferrals = self.snapshot_gate_deferrals.saturating_add(1);
        let deferrals = self.snapshot_gate_deferrals;
        if deferrals == 1 || deferrals.is_multiple_of(Self::SNAPSHOT_GATE_DEFERRAL_REPORT_EVERY) {
            self.report_state_transition(
                "engine loop reconcile",
                "gate",
                format!("snapshot unprepared ({deferrals})"),
            );
        }
    }

    pub(in crate::engine_host) fn adopt_focus_from_background_fact(&mut self) {
        let Some(focused) = self.desktop.recent_focused_window() else {
            return;
        };
        self.adopt_focus_fact(focused, "backgroundFact");
    }

    /// Point the engine at the Space a focus fact names.
    ///
    /// Adoption is Space/display selection only: the engine records no Focus
    /// Owner, so nothing here has to be legalized later. Floating focus still
    /// raises the Floating Layer, because that is a stacking fact rather than
    /// a focus record.
    pub(in crate::engine_host) fn adopt_focus_fact(
        &mut self,
        focused: slat_platform_api::legacy::LiveWindow,
        source: &'static str,
    ) {
        let logical = self.resolve_surface(focused.id(), focused.window.pid);
        // A focus fact naming a Floating Layer window raises the layer that
        // window belongs to, whichever Space the engine currently models.
        let floating_focused = self
            .spaces
            .current_view()
            .is_some_and(|view| view.floating_layer().contains(logical))
            || self
                .spaces
                .window_space(logical)
                .and_then(|space| self.spaces.view(space))
                .is_some_and(|view| view.floating_layer().contains(logical));
        if floating_focused {
            self.raise_floating_windows();
            self.present_backdrop();
            return;
        }
        let Some(space) = self.spaces.window_space(logical) else {
            return;
        };
        let in_current = self
            .spaces
            .current_view()
            .is_some_and(|view| view.window_chain().contains(logical));
        if !in_current
            && !self
                .spaces
                .view(space)
                .is_some_and(|view| view.window_chain().contains(logical))
        {
            return;
        }
        // A focus fact may name a window in a Space the user is not looking at:
        // macOS keeps a per-Space focus memory. Adopting it would point the
        // current tree and the handles at an invisible Space.
        match self.space_is_visible(space) {
            Some(true) => {}
            Some(false) => {
                self.report_invisible_ax_focus(space);
                return;
            }
            None => return,
        }
        self.point_engine_at_focused_space(space, logical, source);
    }
}
