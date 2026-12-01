//! The layout presentation strategy (ADR-0044): layout animation is dual-
//! path. Yielding windows (park path) fly their stand-ins with one AppKit
//! animation through [`NativeAnim`]; fitting windows (direct-write path)
//! take one ordinary write with animation intent and the system tweens the
//! frame (ADR-0044 §1/§4). Every entry routes through the same predicate —
//! target fits the window's live surroundings → direct write, otherwise →
//! stand-in flight — and `layoutTransitionAnimation = false` selects
//! [`spool_domain::InstantPresentation`], which names no animation state at
//! all (ADR-0042 decision 3). The legacy per-window tick timelines
//! (ADR-0041) were retired in ticket 04: no scheduler, no clock, no
//! per-tick presentation remains.

use std::collections::{BTreeMap, BTreeSet};

use spool_domain::{
    AnimationRoute, AnimationTick, CompletionDisposition, DiagnosticEvent, DiagnosticLevel,
    DisplayInfo, FrameTransition, InterruptibleLayoutPresentation, LayoutEffect, LayoutPassReport,
    LayoutPresentation, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus, NativeAnim,
    PassFacts, PresentationBegin, PresentationDecision, Rect, SpaceId, StandInFlight,
    TransitionInterruption, TransitionKind, WindowId, WindowWriting,
};

use super::{EngineDesktop, EngineHost};

/// The layout presentation (ADR-0044): yielding windows (the park path) fly
/// their stand-ins with one AppKit animation through [`NativeAnim`]; fitting
/// windows (the direct-write path) take one ordinary write with animation
/// intent (ADR-0044 §1/§4). The single state machine replaces the retired
/// legacy timelines (ticket 04).
pub(crate) struct CompositePresentation {
    native: NativeAnim,
    /// The `windowFrameAnimation` grant (ADR-0044 §5): the direct-write path
    /// may ask the system to tween. `false` makes every direct write instant
    /// too — the park path keeps flying (its gate is `layoutTransitionAnimation`).
    window_frame_animation: bool,
}

impl CompositePresentation {
    /// `window_frame_animation` is the `windowFrameAnimation` config value.
    /// The flight duration is not carried here: the engine host paces the
    /// AppKit stand-in animations itself (`layoutTransitionDurationMs`).
    pub(crate) fn new(window_frame_animation: bool) -> Self {
        Self {
            native: NativeAnim::default(),
            window_frame_animation,
        }
    }
}

impl LayoutPresentation for CompositePresentation {
    fn decide(
        &mut self,
        window_id: WindowId,
        effect: spool_domain::LayoutEffect,
        from: Option<Rect>,
        pass: &PassFacts,
        present: &spool_domain::PresentFrames,
    ) -> PresentationDecision {
        // Park and proxy effects have their own cover-first semantics; they
        // never fly. They write instantly: the geometry they stage is the
        // identity switch the animation machinery cannot see.
        let LayoutEffect::PlaceRealWindow(to) = effect else {
            return PresentationDecision::Write;
        };
        if self.native.flight(window_id).is_some() {
            // A flight owns this window: retarget/cancel is the flight's
            // business, whatever the current pass can see.
            let route = spool_domain::animation_route(
                spool_domain::AnimationStart::StandInFlight,
                to,
                present,
                window_id,
            );
            return self.native.decide(window_id, from, to, route);
        }
        // Every entry routes through the same dual-path predicate now
        // (ADR-0044 §1): animatable origins may begin, and the target's
        // fit decides the path. Non-animatable origins (Background and the
        // space-switch/startup tails) and off-screen legs write instantly.
        let may_begin = pass.origin.begins_layout_animation();
        let route = spool_domain::animation_route(
            spool_domain::AnimationStart::RealWindow,
            to,
            present,
            window_id,
        );
        let on_screen = |frame: Rect| spool_domain::frame_is_visible(frame, &[pass.screen_bounds]);
        match route {
            // Direct-write path (ADR-0044 §1): the target fits the window's
            // live surroundings — survivor refills (WindowGone), the Split
            // Handle release commit's fitting windows (ticket 03), and every
            // other entry whose target is free. One ordinary write with
            // animation intent, no stand-in, no park. An off-screen leg
            // stays instant (the park-path gate's rule applied to the same
            // ends).
            AnimationRoute::DirectWrite => {
                if may_begin
                    && self.window_frame_animation
                    && from.is_some_and(on_screen)
                    && on_screen(to)
                {
                    PresentationDecision::WriteAnimated
                } else {
                    PresentationDecision::Write
                }
            }
            // Park-path begins gate exactly like the direct-write gate:
            // animatable origins only, and on-screen frames both ends.
            // Everything else writes instantly.
            _ => {
                if may_begin && from.is_some_and(on_screen) && on_screen(to) {
                    self.native.decide(window_id, from, to, route)
                } else {
                    PresentationDecision::Write
                }
            }
        }
    }

    /// Route each hand-over to the owner that claimed it in `decide`. A
    /// native claim whose target no longer matches the begin was left
    /// behind by an aborted pass (for example the park write failed after
    /// decide) — handing it to `native.began` would drop the begin (review
    /// m4), so the stale claim is cleared and the next pass re-decides from
    /// scratch.
    fn began(&mut self, begins: &[PresentationBegin]) {
        let mut live_begins = Vec::new();
        for begin in begins {
            if self.native.has_claim(begin.window_id)
                && self.native.claim_target(begin.window_id) != Some(begin.to)
            {
                self.native.clear_claim(begin.window_id);
                continue;
            }
            live_begins.push(*begin);
        }
        if !live_begins.is_empty() {
            self.native.began(&live_begins);
        }
    }

    fn animated_windows(&self) -> BTreeSet<WindowId> {
        self.native.animated_windows().collect()
    }

    fn is_idle(&self) -> bool {
        self.native.is_idle()
    }

    fn advance(&mut self, _delta_ms: u32) -> Vec<AnimationTick> {
        // The landing request is due work (ADR-0044 §3: one landing per
        // loop boundary). No per-tick frames exist anymore: AppKit drives
        // the flight frames (ticket 04).
        self.native.advance().into_iter().collect()
    }

    fn abandon(&mut self, window_id: WindowId) {
        self.native.abandon(window_id);
    }

    fn abandon_all(&mut self) {
        self.native.abandon_all();
    }

    fn pending_stand_in_flights(&mut self) -> Vec<StandInFlight> {
        self.native.pending_stand_in_flights()
    }

    fn notify_animation_completed(&mut self, window_id: WindowId) -> CompletionDisposition {
        self.native.notify_animation_completed(window_id)
    }

    fn notify_landing_outcome(&mut self, window_id: WindowId, landed: bool) {
        self.native.notify_landing_outcome(window_id, landed);
    }
}

impl InterruptibleLayoutPresentation for CompositePresentation {
    /// The one animation state machine answers every interruption.
    fn interrupt(&mut self, window_id: WindowId) -> Option<TransitionInterruption> {
        self.native.interrupt(window_id)
    }
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: spool_domain::DiagnosticsReporting,
{
    /// Hand queued park-path flights to the platform (ADR-0044 §2): cancel
    /// any animation the stand-in still runs — the spike showed a direct
    /// frame write does not stop one — then start the flight's single
    /// AppKit animation toward the target. One write per flight, zero
    /// per-frame work. A flight the platform cannot start (no proxy, or the
    /// rect conversion failed) drops its flight state with a diagnostic:
    /// no completion would ever fire, and waiting forever hides the
    /// failure (engineering rule 5); the next pass re-routes from live
    /// facts exactly like a refused landing.
    pub(super) fn fly_pending_stand_in_flights(&mut self) {
        for flight in self.presentation.pending_stand_in_flights() {
            self.standins.cancel_stand_in_animation(flight.window_id);
            let started = self.standins.animate_stand_in_frame(
                flight.window_id,
                flight.target,
                self.layout_transition_duration_ms,
            );
            if !started {
                self.report_transition_diagnostic(
                    "stand-in flight failed to start; re-routing on the next pass",
                    vec![flight.window_id],
                );
                self.presentation.abandon(flight.window_id);
            }
        }
    }

    /// The loop-boundary drain (ADR-0044 §2/§3): tiling-off cancel, the
    /// AppKit completion mailbox, one queued landing per boundary, and the
    /// ResizeRequest suppression set kept in step. No per-tick frames
    /// exist and no clock advances: AppKit drives the flight frames and
    /// its completion callbacks mark them done (ticket 04).
    pub(crate) fn drain_transition_completions(&mut self) {
        if !self.engine.effective_tiling_enabled() {
            self.cancel_running_transitions("tiling disabled");
            return;
        }
        // AppKit completion callbacks land on the main run loop between
        // engine iterations; reading their mailbox here is the engine-loop
        // boundary serialization ADR-0044 §3 asks for (no new thread, timer,
        // or run-loop source — ADR-0014). A finished flight may be the only
        // pending work, so the drain runs before the idle gate.
        for stand_in in self.standins.drain_completed_stand_in_animations() {
            self.presentation.notify_animation_completed(stand_in);
        }
        if self.presentation.is_idle() {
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
            let Some(display) = self.target_display() else {
                // No readable display: the landing cannot prove an on-screen
                // rect. Drop the timeline; the cover stays and reconcile
                // converges (ADR-0032: no rollback to the pre-animation frame).
                self.presentation.abandon(tick.window_id);
                retained.push(tick.window_id);
                continue;
            };
            let Some(space) = self.engine.window_space(tick.window_id) else {
                // The window left every Known Space mid-animation: external
                // facts won, the timeline goes without a landing.
                self.presentation.abandon(tick.window_id);
                retained.push(tick.window_id);
                continue;
            };
            let offscreen_corner = self.engine.offscreen_corner();
            let landed_ok = self.engine.land_transition_window(
                space,
                tick.window_id,
                tick.rect,
                display.visible_frame,
                offscreen_corner,
                &self.writer,
                &self.desktop_diagnostics,
                self.standins.as_mut(),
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
        }
        self.standins
            .set_transition_resize_parking_suppressed(&self.presentation.animated_windows());
        if !landed.is_empty() {
            // The landing wrote outside a layout pass, so no pass arms its
            // echo rounds: arm them here with the frame the write asked for.
            let mut report = LayoutPassReport::default();
            for (window_id, target) in &landed {
                report.window_results.push(LayoutWindowReport {
                    window_id: *window_id,
                    transition: FrameTransition {
                        from: Some(*target),
                        to: *target,
                        kind: TransitionKind::Instant,
                    },
                    status: LayoutWindowStatus::Written(LayoutWindowReason::TargetChanged),
                });
            }
            self.arm_layout_echoes(&report);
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
        if self.presentation.is_idle() {
            return;
        }
        let windows = self.presentation.animated_windows();
        for window in &windows {
            self.standins.cancel_stand_in_animation(*window);
        }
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
    pub(super) fn interrupt_transitions_outside_visible_spaces(
        &mut self,
        visible: &BTreeSet<SpaceId>,
    ) {
        let interrupted = self
            .presentation
            .animated_windows()
            .into_iter()
            .filter(|window_id| {
                !self
                    .engine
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
        window_id: WindowId,
        reason: &str,
        display: Option<&DisplayInfo>,
    ) {
        let Some(interruption) = self.presentation.interrupt(window_id) else {
            return;
        };
        self.standins.cancel_stand_in_animation(window_id);
        // A readable Space and display are the only things the landing needs;
        // without both the target is genuinely unavailable and the fallback
        // below applies.
        if let (Some(space), Some(display)) = (self.engine.window_space(window_id), display) {
            // The window's Space just left the visible set, so `AXWindows` no
            // longer lists it: the landing takes the off-Space locator on both
            // legs. Same two-leg landing, same ADR-0021 cover order.
            if self.engine.land_transition_window_off_space(
                space,
                window_id,
                interruption.target,
                display.visible_frame,
                self.engine.offscreen_corner(),
                &self.writer,
                &self.desktop_diagnostics,
                self.standins.as_mut(),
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
        match self
            .writer
            .place_off_space_instant(window_id, interruption.origin, false)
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
                fields.insert("window".into(), window_id.0.to_string());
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
    pub(super) fn cancel_transition_for_external_fact(
        &mut self,
        window_id: WindowId,
        reason: &str,
    ) {
        if self.presentation.interrupt(window_id).is_none() {
            return;
        }
        self.standins.cancel_stand_in_animation(window_id);
        self.standins
            .set_transition_resize_parking_suppressed(&self.presentation.animated_windows());
        self.report_transition_diagnostic_reason(
            "layout transition cancelled",
            BTreeSet::from([window_id]),
            reason,
        );
    }

    /// Cancel the timelines of windows the reconcile no longer manages (the
    /// application terminated or hid them without a per-window fact, ticket
    /// 06). The covers were already dismissed by `retain_presented`; this
    /// keeps no timeline alive to re-present one.
    pub(super) fn cancel_transitions_not_kept(&mut self, keep: &BTreeSet<WindowId>) {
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
            self.standins.cancel_stand_in_animation(*window);
        }
        self.standins
            .set_transition_resize_parking_suppressed(&self.presentation.animated_windows());
        self.report_transition_diagnostic_reason(
            "layout transition cancelled",
            cancelled,
            "window no longer managed",
        );
    }

    pub(crate) fn report_transition_diagnostic(&self, message: &str, windows: Vec<WindowId>) {
        self.report_transition_diagnostic_reason(message, windows.into_iter().collect(), "");
    }

    fn report_transition_diagnostic_reason(
        &self,
        message: &str,
        windows: BTreeSet<WindowId>,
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
                .map(|window_id| window_id.0.to_string())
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
