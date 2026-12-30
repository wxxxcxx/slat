use super::*;
use crate::standin_host::ParkingSuppressionOwner;
use slat_domain::StandInPresenter;
use std::time::Instant;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: slat_domain::DiagnosticsReporting,
{
    /// Hand queued park-path flights to the engine's frame timeline
    /// (ADR-0046 as amended by Item #155, ADR-0047 Amendment): takeoff places
    /// the cover, hands one AppKit animation to the platform and starts the
    /// deadline on the same `now` and [`slat_domain::FrameAnimationSpec`] as
    /// the engine's stand-in timeline. A flight the engine cannot start (no
    /// cover window, or its frame conversion failed) drops its flight state
    /// with a diagnostic: waiting forever would hide the failure (engineering
    /// rule 5); the next pass re-routes from live facts exactly like a refused
    /// landing.
    pub(in crate::engine_host) fn fly_pending_stand_in_flights(&mut self, now: Instant) {
        for flight in self.presentation.pending_stand_in_flights() {
            if self.standins.presented(flight.window_id).is_none() {
                self.report_transition_diagnostic(
                    "stand-in flight failed to start; re-routing on the next pass",
                    vec![flight.window_id],
                );
                self.presentation.abandon(flight.window_id);
                continue;
            }
            self.start_stand_in_frame_animation_with_opacity(
                flight.window_id,
                flight.from,
                flight.target,
                flight.opacity,
                now,
            );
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
        self.sync_transition_parking_suppression();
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
        self.submit_pass_writes_for_settlement(report);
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
            self.sync_transition_parking_suppression();
            return;
        }
        let mut landed = Vec::new();
        let mut retained = Vec::new();
        if let Some(request) = self.presentation.next_landing() {
            if release_windows.contains(&request.window_id) {
                let landed_ok = self.land_proxy_release_window(request.window_id, request.rect);
                self.presentation
                    .notify_landing_outcome(request.window_id, landed_ok);
                if landed_ok {
                    landed.push((request.window_id, request.rect));
                } else {
                    retained.push(request.window_id);
                }
            } else if self.target_display().is_none() {
                // No readable display: the landing cannot prove an on-screen
                // rect. Drop the flight; the cover stays and reconcile
                // converges (ADR-0032: no rollback to the pre-animation frame).
                self.presentation.abandon(request.window_id);
                retained.push(request.window_id);
            } else if let Some(space) = self.spaces.window_space(request.window_id) {
                let registry = super::super::writers::registry_writer(&self.writer, &self.identity);
                let reader = super::super::registry_ports::RegistryReader::new(
                    &self.desktop,
                    &self.identity,
                );
                let landed_ok = self.spaces.land_transition_window(
                    space,
                    request.window_id,
                    request.rect,
                    &registry,
                    &self.desktop_diagnostics,
                    &mut self.standins,
                    Some(&reader),
                );
                self.presentation
                    .notify_landing_outcome(request.window_id, landed_ok);
                if landed_ok {
                    landed.push((request.window_id, request.rect));
                } else {
                    retained.push(request.window_id);
                }
            } else {
                // The window left every Known Space mid-animation: external
                // facts won, the flight goes without a landing.
                self.presentation.abandon(request.window_id);
                retained.push(request.window_id);
            }
        }
        self.sync_transition_parking_suppression();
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
                            },
                        )
                    })
                })
                .collect::<Vec<_>>();
            self.echo_ledger
                .arm_pass_writes(std::time::Instant::now(), &writes);
            let settlement_writes = landed
                .iter()
                .filter_map(|(window_id, target)| {
                    self.active_surface(*window_id).map(|surface| {
                        let kind = self.desired_window_kind_for(*window_id);
                        (surface, None, *target, kind, false)
                    })
                })
                .collect::<Vec<_>>();
            self.submit_desired_writes(&settlement_writes);
            self.report_transition_diagnostic(
                "layout transitions landed",
                landed.iter().map(|(window_id, _)| *window_id).collect(),
            );
            // Keep floating windows and any still-flying floating release
            // covers raised above newly landed tiled windows.
            self.raise_floating_windows();
            for window_id in self.presentation.release_proxy_windows() {
                self.standins.order_in_standin(window_id);
            }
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
            self.sync_transition_parking_suppression();
            return;
        }
        let windows = self.presentation.animated_windows();
        self.presentation.abandon_all();
        self.sync_transition_parking_suppression();
        self.report_transition_diagnostic_reason("layout transitions cancelled", windows, reason);
    }

    /// Push the current in-flight transition window set to `StandInHost`'s
    /// `Transition` parking-suppression lease.
    pub(in crate::engine_host) fn sync_transition_parking_suppression(&mut self) {
        self.standins.set_parking_suppressed(
            ParkingSuppressionOwner::Transition,
            &self.presentation.animated_windows(),
        );
    }

    /// Resolve every running transition whose window left the visible Spaces
    /// (ticket 06). A Space switch or a display topology change hands the
    /// leaving Space's animations here on the reconcile tick, so the switch
    /// path itself does no extra work; a window still on a visible Space keeps
    /// animating (a surviving display's reflow re-targets it through the
    /// normal pass). `visible` is the full Visible set: a native fullscreen
    /// Space is still visible to the user, so its transitions are not
    /// interrupted just because Slat does not own the Space.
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
        self.sync_transition_parking_suppression();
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
                .set_mode(window_id, slat_domain::StandInMode::Resident);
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
                &mut self.standins,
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
        self.sync_transition_parking_suppression();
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
        self.sync_transition_parking_suppression();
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
