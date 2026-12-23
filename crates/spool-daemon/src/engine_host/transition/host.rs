use super::*;
use std::time::Instant;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: spool_domain::DiagnosticsReporting,
{
    /// Hand queued park-path flights to the engine's frame timeline
    /// (ADR-0046 as amended by Item #155, ADR-0047 Amendment): takeoff places
    /// the cover, hands one AppKit animation to the platform and starts the
    /// deadline on the same `now` and [`spool_domain::FrameAnimationSpec`] as
    /// the engine's stand-in timeline. A flight the engine cannot start (no
    /// cover window, or its frame conversion failed) drops its flight state
    /// with a diagnostic: waiting forever would hide the failure (engineering
    /// rule 5); the next pass re-routes from live facts exactly like a refused
    /// landing.
    pub(in crate::engine_host) fn fly_pending_stand_in_flights(&mut self, now: Instant) {
        for flight in self.presentation.pending_stand_in_flights() {
            if self.standins.stand_in_rect(flight.window_id).is_none() {
                self.report_transition_diagnostic(
                    "stand-in flight failed to start; re-routing on the next pass",
                    vec![flight.window_id],
                );
                self.presentation.abandon(flight.window_id);
                self.settle_pending_maximize_exit_siblings(flight.window_id);
                continue;
            }
            self.start_stand_in_frame_animation(flight.window_id, flight.from, flight.target, now);
        }
    }

    /// The post-pass tail both layout landings share (ADR-0044 §2): hand
    /// the pass's begins to the presentation, start the stand-in flights it
    /// queued, keep the ResizeRequest suppression set in step with the
    /// animated windows, and arm the echo rounds for the frames the pass
    /// wrote. Every layout entry calls this once, in this order — the
    /// order is the protocol, so it stays private to the transition module.
    pub(in crate::engine_host) fn finish_layout_pass(
        &mut self,
        report: &LayoutPassReport,
        begins: &[PresentationBegin],
        pass_now: Instant,
    ) {
        if !begins.is_empty() {
            self.presentation.began(begins);
            self.report_transition_diagnostic(
                "layout transitions begun",
                begins.iter().map(|begin| begin.window_id).collect(),
            );
        }
        self.fly_pending_stand_in_flights(pass_now);
        self.standins
            .set_transition_resize_parking_suppressed(&self.presentation.animated_windows());
        let writes = report
            .window_results
            .iter()
            .filter(|result| matches!(result.status, LayoutWindowStatus::Written(_)))
            .filter_map(|result| {
                self.active_surface(result.window_id)
                    .map(|surface| (surface, result.transition))
            })
            .collect::<Vec<_>>();
        self.echo_ledger
            .arm_pass_writes(std::time::Instant::now(), &writes);
    }

    /// Compute the real window's target rect when releasing a parked proxy
    /// (ToggleFloating Tiled→Floating or Toggle tiling off): uses the window's
    /// real/captured size centered on the stand-in's current rect, clamped to
    /// the visible display bounds when known.
    pub(in crate::engine_host) fn proxy_release_target_rect(
        &self,
        window_id: LogicalWindowId,
        proxy_rect: Rect,
        visible_frame: Option<Rect>,
    ) -> Rect {
        let real_size = self
            .standins
            .standin_snapshot_target(window_id)
            .map(|target| target.best_capture_size)
            .or_else(|| {
                self.spaces
                    .window_space(window_id)
                    .and_then(|space| self.spaces.layout_memory_for_space(space))
                    .and_then(|memory| memory.remembered_live_frame(window_id))
                    .map(|frame| frame.size)
            })
            .filter(|size| size.width > 0.0 && size.height > 0.0)
            .unwrap_or(proxy_rect.size);
        let centered = super::super::standins::centered_reveal(proxy_rect, real_size);
        match visible_frame {
            Some(bounds) => {
                let width = centered.size.width.min(bounds.size.width);
                let height = centered.size.height.min(bounds.size.height);
                let max_x = (bounds.origin.x + bounds.size.width - width).max(bounds.origin.x);
                let max_y = (bounds.origin.y + bounds.size.height - height).max(bounds.origin.y);
                Rect::new(
                    centered.origin.x.clamp(bounds.origin.x, max_x),
                    centered.origin.y.clamp(bounds.origin.y, max_y),
                    width,
                    height,
                )
            }
            None => centered,
        }
    }

    /// Animate a parked proxy stand-in from its current cover rect to the real
    /// window's target rect, then unpark the real window directly beneath the
    /// stand-in and fade out the stand-in on landing. Falls back to direct
    /// unpark + fade when animation is off or no cover is presented.
    pub(in crate::engine_host) fn begin_proxy_release_animation(
        &mut self,
        window_id: LogicalWindowId,
        from: Rect,
        target: Rect,
        now: Instant,
    ) {
        let animation_enabled = spool_domain::is_layout_animation_enabled(self.spaces.config());
        let cover_present = self.standins.stand_in_rect(window_id).is_some();
        let space_visible = self
            .spaces
            .window_space(window_id)
            .and_then(|space| {
                self.desktop.displays().ok().map(|displays| {
                    displays
                        .iter()
                        .any(|display| display.current_space == Some(space))
                })
            })
            .unwrap_or(false);
        if animation_enabled && cover_present && space_visible {
            self.presentation.begin_cover_flight(
                window_id,
                from,
                target,
                spool_domain::FlightIntent::ReleaseProxy,
            );
            self.fly_pending_stand_in_flights(now);
            self.standins
                .set_transition_resize_parking_suppressed(&self.presentation.animated_windows());
            return;
        }
        self.land_proxy_release_window(window_id, target);
    }

    fn land_proxy_release_window(&mut self, window_id: LogicalWindowId, target: Rect) -> bool {
        let Some(surface) = self.active_surface(window_id) else {
            self.standins.dismiss(window_id);
            self.standins.unregister_snapshot(window_id);
            return false;
        };
        let fade_out_ms = u64::from(self.spaces.config().standin_fade_out_duration_ms);
        match self.writer.write(surface, WriteIntent::unpark(target)) {
            Ok(()) => {
                self.standins.dismiss_with_fade(window_id, fade_out_ms);
                self.standins.unregister_snapshot(window_id);
                if let Some(space) = self.spaces.window_space(window_id)
                    && let Some(memory) = self.spaces.layout_memory_mut_for_space(Some(space))
                {
                    memory.record_applied(window_id, LayoutEffect::PlaceRealWindow(target));
                    memory.record_live_frame(window_id, target);
                }
                true
            }
            Err(error) => {
                self.report_window_error(
                    "proxy release unpark refused",
                    surface,
                    error.to_string(),
                );
                false
            }
        }
    }

    /// The loop-boundary drain (ADR-0044 §2/§3): tiling-off cancel, one
    /// queued landing per boundary, and the ResizeRequest suppression set
    /// kept in step. No tick work also lands here: the engine's frame animator
    /// reports a finished stand-in timeline at the tick that lands its frame
    /// (ADR-0046, Item #155), and this boundary serializes the landings
    /// (ADR-0014: no new thread, timer or run-loop source). A finished flight
    /// may be the only pending work, so the drain runs before the idle gate.
    pub(crate) fn drain_transition_completions(&mut self) {
        let release_windows = self.presentation.release_proxy_windows();
        if !self.facts.effective_tiling_enabled() {
            if release_windows.is_empty() {
                self.cancel_running_transitions("tiling disabled");
                return;
            }
            self.cancel_transitions_not_kept(&release_windows);
        }
        if self.presentation.is_idle() {
            // A completion can retire the last flight without a landing (the
            // resident cover-only flight, Finding 4). The suppression set
            // must follow it even though no pass or landing below runs, or
            // the window's `ResizeRequest` parking stays suppressed until an
            // unrelated layout pass.
            self.standins
                .set_transition_resize_parking_suppressed(&BTreeSet::new());
            return;
        }
        let mut landed = Vec::new();
        let mut retained = Vec::new();
        for tick in self.presentation.advance(0) {
            // Every tick is a finished landing now; the unfinished branch
            // exists only because the contract still carries it (the
            // landing emission is not a tick, ADR-0044 §3).
            debug_assert!(tick.finished, "no per-tick frames exist (ticket 04)");
            if !tick.finished {
                continue;
            }
            if release_windows.contains(&tick.window_id) {
                let landed_ok = self.land_proxy_release_window(tick.window_id, tick.rect);
                self.presentation
                    .notify_landing_outcome(tick.window_id, landed_ok);
                if landed_ok {
                    landed.push((tick.window_id, tick.rect));
                } else {
                    retained.push(tick.window_id);
                }
                continue;
            }
            let Some(_display) = self.target_display() else {
                // No readable display: the landing cannot prove an on-screen
                // rect. Drop the flight; the cover stays and reconcile
                // converges (ADR-0032: no rollback to the pre-animation frame).
                self.presentation.abandon(tick.window_id);
                retained.push(tick.window_id);
                self.settle_pending_maximize_exit_siblings(tick.window_id);
                continue;
            };
            let Some(space) = self.spaces.window_space(tick.window_id) else {
                // The window left every Known Space mid-animation: external
                // facts won, the flight goes without a landing.
                self.presentation.abandon(tick.window_id);
                retained.push(tick.window_id);
                self.settle_pending_maximize_exit_siblings(tick.window_id);
                continue;
            };
            let registry = super::super::writers::registry_writer(&self.writer, &self.identity);
            let reader =
                super::super::registry_ports::RegistryReader::new(&self.desktop, &self.identity);
            let landed_ok = self.spaces.land_transition_window(
                space,
                tick.window_id,
                tick.rect,
                &registry,
                &self.desktop_diagnostics,
                self.standins.as_mut(),
                Some(&reader),
            );
            if landed_ok {
                self.presentation
                    .notify_landing_outcome(tick.window_id, true);
                landed.push((tick.window_id, tick.rect));
            } else {
                self.presentation
                    .notify_landing_outcome(tick.window_id, false);
                retained.push(tick.window_id);
            }
            // The target's landing is the deferred Maximize exit sibling
            // restore's endpoint: settle the siblings only after the target
            // has landed (or its landing was refused and retained).
            self.settle_pending_maximize_exit_siblings(tick.window_id);
        }
        self.standins
            .set_transition_resize_parking_suppressed(&self.presentation.animated_windows());
        if !landed.is_empty() {
            // The landing wrote outside a layout pass, so no pass arms its
            // echo rounds: arm them here with the frame the write asked for.
            let writes = landed
                .iter()
                .filter_map(|(window_id, target)| {
                    self.active_surface(*window_id).map(|surface| {
                        (
                            surface,
                            FrameTransition {
                                from: Some(*target),
                                to: *target,
                                kind: TransitionKind::Instant,
                            },
                        )
                    })
                })
                .collect::<Vec<_>>();
            self.echo_ledger
                .arm_pass_writes(std::time::Instant::now(), &writes);
            self.report_transition_diagnostic(
                "layout transitions landed",
                landed.iter().map(|(window_id, _)| *window_id).collect(),
            );
        }
        if !retained.is_empty() {
            self.report_transition_diagnostic(
                "layout transition landings retained until reconcile converges",
                retained,
            );
        }
    }

    /// Cancels every running transition without landing. The covers stay;
    /// the reconcile convergence path owns them from here.
    pub(crate) fn cancel_running_transitions(&mut self, reason: &str) {
        self.cancel_stand_in_frame_animations(reason);
        if self.presentation.is_idle() {
            self.standins
                .set_transition_resize_parking_suppressed(&BTreeSet::new());
            return;
        }
        let windows = self.presentation.animated_windows();
        self.presentation.abandon_all();
        self.standins
            .set_transition_resize_parking_suppressed(&BTreeSet::new());
        self.report_transition_diagnostic_reason("layout transitions cancelled", windows, reason);
    }

    /// Resolve every running transition whose window left the visible Spaces
    /// (ticket 06). A Space switch or a display topology change hands the
    /// leaving Space's animations here on the reconcile tick, so the switch
    /// path itself does no extra work; a window still on a visible Space keeps
    /// animating (a surviving display's reflow re-targets it through the
    /// normal pass). `visible` is the full Visible set: a native fullscreen
    /// Space is still visible to the user, so its transitions are not
    /// interrupted just because Spool does not own the Space.
    pub(in crate::engine_host) fn interrupt_transitions_outside_visible_spaces(
        &mut self,
        visible: &BTreeSet<SpaceId>,
    ) {
        let interrupted = self
            .presentation
            .animated_windows()
            .into_iter()
            .filter(|window_id| {
                !self
                    .spaces
                    .window_space(*window_id)
                    .is_some_and(|space| visible.contains(&space))
            })
            .collect::<Vec<_>>();
        if interrupted.is_empty() {
            return;
        }
        let display = self.target_display();
        for window_id in interrupted {
            self.finalize_interrupted_transition(
                window_id,
                "space no longer visible",
                display.as_ref(),
            );
        }
        self.standins
            .set_transition_resize_parking_suppressed(&self.presentation.animated_windows());
    }

    /// One interrupted transition: land on the newest target (ADR-0032: newer
    /// facts win, no rollback). A refused landing is *not* a missing target:
    /// the cover stays and the reconcile convergence path owns it, exactly as
    /// ticket 04 decided for every landing. Only when there is genuinely no
    /// target — the window left every Known Space, or no display is readable —
    /// is the pre-animation frame restored (ADR-0040's cancel semantics). The
    /// path taken is always diagnosed, and the landing/restore diagnoses are
    /// mutually exclusive.
    fn finalize_interrupted_transition(
        &mut self,
        window_id: LogicalWindowId,
        reason: &str,
        display: Option<&DisplayInfo>,
    ) {
        let Some(interruption) = self.presentation.interrupt(window_id) else {
            return;
        };
        self.forget_stand_in_frame_animation(window_id);
        self.standins.end_stand_in_frame_timeline(window_id);
        // A resident cover-only flight has no real-window landing frame
        // (ADR-0044 §3 two-frame separation): its visible endpoint is the
        // proxy rect, while the real window already sits at the offscreen
        // park this flight's begin wrote. Interrupting it stops the tween and
        // pins the resident cover to that newest target; the cover stays
        // presented and registered so macOS hides it with its Space and shows
        // it again when the Space returns. The real window stays parked —
        // never a place write at the visible proxy rect.
        let Some(landing) = interruption.landing else {
            self.standins
                .set_mode(window_id, spool_domain::StandInMode::Resident);
            let target = interruption.target;
            if !self.standins.set_stand_in_frame(window_id, target) {
                let mut fields = BTreeMap::new();
                fields.insert("window".into(), self.window_label(window_id).to_string());
                fields.insert("reason".into(), reason.into());
                fields.insert("detail".into(), "stand-in frame write refused".into());
                self.desktop_diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Error,
                    "layout transition resident cover frame refused",
                    fields,
                    BTreeMap::new(),
                ));
            }
            self.report_transition_diagnostic_reason(
                "layout transition resident cover interrupted; cover kept at its target",
                BTreeSet::from([window_id]),
                reason,
            );
            return;
        };
        // A readable Space and display are the only things the landing needs;
        // without both the target is genuinely unavailable and the fallback
        // below applies.
        if let (Some(space), Some(_display)) = (self.spaces.window_space(window_id), display) {
            // The window's Space just left the visible set, so `AXWindows` no
            // longer lists it: the landing takes the off-Space entry point.
            // Same single-`Unpark` landing, same ADR-0021 cover order.
            let registry = super::super::writers::registry_writer(&self.writer, &self.identity);
            let reader =
                super::super::registry_ports::RegistryReader::new(&self.desktop, &self.identity);
            if self.spaces.land_transition_window_off_space(
                space,
                window_id,
                landing,
                &registry,
                &self.desktop_diagnostics,
                self.standins.as_mut(),
                Some(&reader),
            ) {
                self.report_transition_diagnostic_reason(
                    "layout transition landed at its newest target",
                    BTreeSet::from([window_id]),
                    reason,
                );
            } else {
                // The target exists but the write was refused. Rolling back
                // here would overwrite the newest intent (ADR-0032) and
                // contradict the retained-until-reconcile state the landing
                // already announced, so no restore is attempted: the cover
                // stays and reconcile converges.
                self.report_transition_diagnostic_reason(
                    "layout transition landing retained until reconcile converges",
                    BTreeSet::from([window_id]),
                    reason,
                );
            }
            return;
        }
        let Some(surface) = self.active_surface(window_id) else {
            return;
        };
        match self
            .writer
            .write(surface, WriteIntent::unpark(interruption.origin))
        {
            Ok(()) => {
                self.standins.dismiss(window_id);
                self.standins.unregister_snapshot(window_id);
                self.report_transition_diagnostic_reason(
                    "layout transition restored its pre-animation frame",
                    BTreeSet::from([window_id]),
                    reason,
                );
            }
            Err(error) => {
                let mut fields = BTreeMap::new();
                fields.insert("window".into(), self.window_label(window_id).to_string());
                fields.insert("reason".into(), reason.into());
                fields.insert("detail".into(), error.to_string());
                fields.insert("fallback".into(), "reconcile".into());
                self.desktop_diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Error,
                    "transition pre-animation restore refused",
                    fields,
                    BTreeMap::new(),
                ));
                self.report_transition_diagnostic_reason(
                    "layout transition landing retained until reconcile converges",
                    BTreeSet::from([window_id]),
                    reason,
                );
            }
        }
    }

    /// Cancel one window's transition because an external fact (the window
    /// vanished or was minimized) took it away mid-animation (ticket 06). No
    /// landing write happens: the cover stays where it is and the reconcile
    /// convergence path dismisses it. Never silent.
    pub(in crate::engine_host) fn cancel_transition_for_external_fact(
        &mut self,
        window_id: LogicalWindowId,
        reason: &str,
    ) {
        if self.presentation.interrupt(window_id).is_none() {
            return;
        }
        self.forget_stand_in_frame_animation(window_id);
        self.standins
            .set_transition_resize_parking_suppressed(&self.presentation.animated_windows());
        self.report_transition_diagnostic_reason(
            "layout transition cancelled",
            BTreeSet::from([window_id]),
            reason,
        );
    }

    /// Cancel the flights of windows the reconcile no longer manages (the
    /// application terminated or hid them without a per-window fact, ticket
    /// 06). The covers were already dismissed by `retain_presented`; this
    /// keeps no flight alive to re-present one.
    pub(in crate::engine_host) fn cancel_transitions_not_kept(
        &mut self,
        keep: &BTreeSet<LogicalWindowId>,
    ) {
        let cancelled = self
            .presentation
            .animated_windows()
            .difference(keep)
            .copied()
            .collect::<Vec<_>>();
        if cancelled.is_empty() {
            return;
        }
        let cancelled = cancelled
            .into_iter()
            .filter(|window_id| self.presentation.interrupt(*window_id).is_some())
            .collect::<BTreeSet<_>>();
        if cancelled.is_empty() {
            return;
        }
        for window in &cancelled {
            self.forget_stand_in_frame_animation(*window);
            self.standins.end_stand_in_frame_timeline(*window);
        }
        self.standins
            .set_transition_resize_parking_suppressed(&self.presentation.animated_windows());
        self.report_transition_diagnostic_reason(
            "layout transition cancelled",
            cancelled,
            "window no longer managed",
        );
    }

    pub(crate) fn report_transition_diagnostic(
        &self,
        message: &str,
        windows: Vec<LogicalWindowId>,
    ) {
        self.report_transition_diagnostic_reason(message, windows.into_iter().collect(), "");
    }

    pub(in crate::engine_host) fn report_transition_diagnostic_reason(
        &self,
        message: &str,
        windows: BTreeSet<LogicalWindowId>,
        reason: &str,
    ) {
        if windows.is_empty() {
            return;
        }
        let mut fields = BTreeMap::new();
        fields.insert(
            "windows".into(),
            windows
                .iter()
                .map(|window_id| self.window_label(*window_id).to_string())
                .collect::<Vec<_>>()
                .join(","),
        );
        if !reason.is_empty() {
            fields.insert("reason".into(), reason.into());
        }
        self.diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            message,
            fields,
            BTreeMap::new(),
        ));
    }
}
