//! Per-window layout-transition timelines advanced by the engine loop tick
//! (ADR-0041, ticket 02: begin and play to the end only).
//!
//! The scheduler owns no ports and reads no live facts: the layout path hands
//! it from/to rects, the engine loop advances the millisecond clock once per
//! tick, and the caller presents the returned frames through the stand-in
//! presenter. Beginning over a running timeline redirects it from the frame
//! it shows now (ticket 03) toward the newest target over half the configured
//! duration (spec Q8), so the eventual landing always matches the newest
//! layout and the animation never replays the path it has already covered.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use spool_domain::{
    AnimationRoute, AnimationTick, CompletionDisposition, DiagnosticEvent, DiagnosticLevel,
    DisplayInfo, FollowTakeover, FrameTransition, InterruptibleLayoutPresentation, LayoutEffect,
    LayoutPassReport, LayoutPresentation, LayoutWindowReason, LayoutWindowReport,
    LayoutWindowStatus, NativeAnim, PassFacts, PresentationBegin, PresentationDecision, Rect,
    SpaceId, StandInContent, StandInFlight, TransitionHold, TransitionInterruption, TransitionKind,
    TransitionTimeline, WindowId, WindowWriting, transition_decision,
};

use super::{EngineDesktop, EngineHost};

/// One window's active transition, stamped on the scheduler's clock.
struct ActiveTransition {
    timeline: TransitionTimeline,
    started_at_ms: u64,
    /// The frame the real window showed before this transition first covered
    /// it. A redirect keeps it: it is the restore point when an external fact
    /// makes the newest target unobtainable (ticket 06), not an intermediate
    /// frame.
    origin: Rect,
}

/// A frame the scheduler wants presented on this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionFrame {
    pub window: WindowId,
    pub rect: Rect,
    /// The timeline reached its target on this tick. It is removed from the
    /// scheduler exactly once with this flag set; the caller owns the one
    /// two-phase landing and the stand-in withdrawal (ADR-0021 order).
    pub finished: bool,
}

/// Advances one transition timeline per animating window on the engine tick.
pub struct TransitionScheduler {
    duration_ms: u32,
    clock_ms: u64,
    active: HashMap<WindowId, ActiveTransition>,
}

impl TransitionScheduler {
    pub fn new(duration_ms: u32) -> Self {
        Self {
            duration_ms,
            clock_ms: 0,
            active: HashMap::new(),
        }
    }

    /// Begin a transition for `window` from `from` to `to` at the current
    /// clock. A window that is already animating redirects from progress
    /// (ticket 03, ADR-0032: newest facts win): the timeline it shows now
    /// becomes the new `from` — the caller's `from` is ignored — and the
    /// redirected segment runs half the configured duration (spec Q8), so
    /// rapid retargets still converge and never replay the covered path.
    pub fn begin(&mut self, window: WindowId, from: Rect, to: Rect) {
        let redirect_from = self.active.get(&window).map(|running| {
            let elapsed_ms =
                (self.clock_ms - running.started_at_ms).min(u64::from(u32::MAX)) as u32;
            running.timeline.frame_at(elapsed_ms)
        });
        // The pre-animation frame survives a redirect: a later interruption
        // restores what the window showed before the whole episode began.
        let origin = self
            .active
            .get(&window)
            .map_or(from, |running| running.origin);
        let (from, duration_ms) = match redirect_from {
            Some(current) => (current, self.duration_ms / 2),
            None => (from, self.duration_ms),
        };
        self.active.insert(
            window,
            ActiveTransition {
                timeline: TransitionTimeline::new(from, to, duration_ms),
                started_at_ms: self.clock_ms,
                origin,
            },
        );
    }

    /// Advance the clock by `delta_ms` and return one frame per animating
    /// window, ordered by window id for deterministic presentation. Finished
    /// timelines are removed here and reported exactly once, with `finished`
    /// set and `rect` equal to the target the landing must write.
    pub fn advance(&mut self, delta_ms: u32) -> Vec<TransitionFrame> {
        self.clock_ms += u64::from(delta_ms);
        let clock = self.clock_ms;
        let mut frames = Vec::with_capacity(self.active.len());
        self.active.retain(|window, transition| {
            let elapsed_ms = (clock - transition.started_at_ms).min(u64::from(u32::MAX)) as u32;
            let finished = elapsed_ms >= transition.timeline.duration_ms();
            frames.push(TransitionFrame {
                window: *window,
                rect: transition.timeline.frame_at(elapsed_ms),
                finished,
            });
            !finished
        });
        frames.sort_by_key(|frame| frame.window);
        frames
    }

    /// The scheduler facts the next settled pass needs: per animating window,
    /// the rect its stand-in shows now and the rect its timeline ends on.
    /// `current_rect` re-derives the last presented frame from the clock, so
    /// it is exactly what the stand-in shows without extra state.
    pub fn holds(&self) -> BTreeMap<WindowId, TransitionHold> {
        self.active
            .iter()
            .map(|(window, active)| {
                let elapsed_ms =
                    (self.clock_ms - active.started_at_ms).min(u64::from(u32::MAX)) as u32;
                (
                    *window,
                    TransitionHold {
                        current_rect: active.timeline.frame_at(elapsed_ms),
                        target: active.timeline.to(),
                    },
                )
            })
            .collect()
    }

    /// Every animating window, ascending — the ResizeRequest suppression set.
    pub fn windows(&self) -> BTreeSet<WindowId> {
        self.active.keys().copied().collect()
    }

    /// Drop `window`'s timeline without landing: external facts won (the
    /// window disappeared mid-animation), the reconcile convergence path
    /// takes over from here.
    pub fn cancel(&mut self, window: WindowId) {
        self.active.remove(&window);
    }

    /// Drop `window`'s timeline and hand back the facts needed to resolve it
    /// away from the next tick (ticket 06): the newest target and the frame
    /// the window showed before the animation first covered it.
    pub fn interrupt(&mut self, window: WindowId) -> Option<TransitionInterruption> {
        let active = self.active.remove(&window)?;
        Some(TransitionInterruption {
            window_id: window,
            origin: active.origin,
            target: active.timeline.to(),
        })
    }

    /// Hand `window`'s timeline to the pointer's follow clock (ticket 07):
    /// the timeline leaves without landing and the caller gets the frame the
    /// window showed before the animation first covered it. The follow clock
    /// owns the presentation from here; a canceled gesture lands the newest
    /// layout target and uses this origin only when no target can be read.
    pub fn take_over(&mut self, window: WindowId) -> Option<Rect> {
        self.active.remove(&window).map(|active| active.origin)
    }

    /// Drop every timeline without landing (tiling turned off mid-animation).
    pub fn cancel_all(&mut self) {
        self.active.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }
}

/// The `TimelineAnim` layout presentation (ADR-0042): changed windows animate
/// through stand-in timelines. It owns the scheduler — timeline, redirect,
/// tick advancement — and answers each changed window with the domain's
/// [`transition_decision`] body, its branches the pre-strategy decision
/// verbatim. New animations begin from the passes [`spool_domain::PassOrigin`]
/// marks as animating (command entries, Manual Reconcile, display reflow,
/// removal reflows); a running one is held or redirected no matter where the
/// pass came from.
pub(crate) struct TimelineAnim {
    scheduler: TransitionScheduler,
}

impl TimelineAnim {
    pub(crate) fn new(scheduler: TransitionScheduler) -> Self {
        Self { scheduler }
    }

    /// The window's running timeline entry, if any: the same hold state
    /// [`LayoutPresentation::decide`] reads, exposed for reroute gates that
    /// must not take a window the timeline already holds parked behind its
    /// stand-in (ticket 02's direct-write reroute, ADR-0044 §1).
    pub(crate) fn hold(&self, window_id: WindowId) -> Option<TransitionHold> {
        self.scheduler.holds().get(&window_id).copied()
    }
}

impl LayoutPresentation for TimelineAnim {
    fn decide(
        &mut self,
        window_id: WindowId,
        effect: spool_domain::LayoutEffect,
        from: Option<Rect>,
        pass: &PassFacts,
        _: &spool_domain::PresentFrames,
    ) -> PresentationDecision {
        // The pass never mutates the scheduler (its begins are handed over
        // after the landing), so `holds()` is exactly the state the
        // pre-strategy directive carried into a pass.
        let hold = self.scheduler.holds().get(&window_id).copied();
        let may_begin = pass.origin.begins_layout_animation();
        transition_decision(effect, from, hold, may_begin, pass.screen_bounds)
    }

    fn began(&mut self, begins: &[PresentationBegin]) {
        for begin in begins {
            self.scheduler.begin(begin.window_id, begin.from, begin.to);
        }
    }

    fn animated_windows(&self) -> BTreeSet<WindowId> {
        self.scheduler.windows()
    }

    fn is_idle(&self) -> bool {
        self.scheduler.is_empty()
    }

    fn advance(&mut self, delta_ms: u32) -> Vec<AnimationTick> {
        self.scheduler
            .advance(delta_ms)
            .into_iter()
            .map(|frame| AnimationTick {
                window_id: frame.window,
                rect: frame.rect,
                finished: frame.finished,
            })
            .collect()
    }

    fn abandon(&mut self, window_id: WindowId) {
        self.scheduler.cancel(window_id);
    }

    fn abandon_all(&mut self) {
        self.scheduler.cancel_all();
    }
}

impl InterruptibleLayoutPresentation for TimelineAnim {
    fn interrupt(&mut self, window_id: WindowId) -> Option<TransitionInterruption> {
        self.scheduler.interrupt(window_id)
    }

    /// Ticket 07: the Split Handle drag takes a cascade window's running
    /// timeline over. The scheduler drops it without landing, so from
    /// MouseDown on the gesture's per-tick presents are the only presentation
    /// clock on that window; the hand-back's `origin` is the last-resort frame
    /// for a cancel that finds no newest target.
    fn take_over_for_follow(&mut self, window_id: WindowId) -> Option<FollowTakeover> {
        self.scheduler
            .take_over(window_id)
            .map(|origin| FollowTakeover { window_id, origin })
    }
}

/// The expansion-period composite presentation (ADR-0044 §6): yielding
/// windows (the park path) fly their stand-ins with one AppKit animation
/// through [`NativeAnim`]; every other entry keeps today's
/// [`TimelineAnim`] behavior verbatim, so non-rerouted entries stay byte-for-
/// byte compatible until ticket 04 retires the timeline. The swap entry
/// therefore consumes zero scheduler entries.
pub(crate) struct CompositePresentation {
    timeline: TimelineAnim,
    native: NativeAnim,
}

impl CompositePresentation {
    pub(crate) fn new(duration_ms: u32) -> Self {
        Self {
            timeline: TimelineAnim::new(TransitionScheduler::new(duration_ms)),
            native: NativeAnim::default(),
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
        // never fly. They stay on the legacy path exactly as today.
        let LayoutEffect::PlaceRealWindow(to) = effect else {
            return self.timeline.decide(window_id, effect, from, pass, present);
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
        // Expansion period (ADR-0044 §6): only the swap entry reroutes its
        // yielding windows to the AppKit-native park path. Every other
        // origin — insert, ratio, Slot Profile, Manual Reconcile, display
        // reflow, the interactive passes — keeps the legacy timeline
        // verbatim until the later tickets flip them. PassOrigin::Swap is
        // itself an animatable origin, so the bare equality is the gate.
        let may_begin = pass.origin == spool_domain::PassOrigin::Swap;
        let route = spool_domain::animation_route(
            spool_domain::AnimationStart::RealWindow,
            to,
            present,
            window_id,
        );
        match route {
            AnimationRoute::DirectWrite => {
                // Ticket 02 (ADR-0044 §1): the WindowGone entry reroutes its
                // survivor refill to the direct-write path — one ordinary
                // write with animation intent, no stand-in, no park. The
                // window must be free: a running timeline holds the real
                // window parked behind its stand-in (the flight check above
                // already gave native flights their say), and the on-screen
                // gate keeps an off-screen leg instant, the park-path gate's
                // rule applied to the same ends. Every other origin keeps
                // the legacy timeline verbatim.
                if pass.origin == spool_domain::PassOrigin::WindowGone
                    && self.timeline.hold(window_id).is_none()
                {
                    let on_screen =
                        |frame: Rect| spool_domain::frame_is_visible(frame, &[pass.screen_bounds]);
                    if from.is_some_and(on_screen) && on_screen(to) {
                        return PresentationDecision::WriteAnimated;
                    }
                }
                self.timeline.decide(window_id, effect, from, pass, present)
            }
            // Park-path begins gate exactly like the timeline's fresh
            // begins: animating origins only, and on-screen frames both
            // ends. Everything else writes instantly through the timeline.
            _ => {
                let on_screen =
                    |frame: Rect| spool_domain::frame_is_visible(frame, &[pass.screen_bounds]);
                if may_begin && from.is_some_and(on_screen) && on_screen(to) {
                    self.native.decide(window_id, from, to, route)
                } else {
                    self.timeline.decide(window_id, effect, from, pass, present)
                }
            }
        }
    }

    /// Route each hand-over to the owner that claimed it in `decide`. A
    /// native claim whose target no longer matches the begin was left
    /// behind by an aborted pass (for example the park write failed after
    /// decide) — handing it to `native.began` would drop the begin and the
    /// timeline would never receive it (review m4), so the stale claim is
    /// cleared and the timeline takes the begin.
    fn began(&mut self, begins: &[PresentationBegin]) {
        let mut native_begins = Vec::new();
        let mut timeline_begins = Vec::new();
        for begin in begins {
            if self.native.has_claim(begin.window_id) {
                if self.native.claim_target(begin.window_id) == Some(begin.to) {
                    native_begins.push(*begin);
                } else {
                    self.native.clear_claim(begin.window_id);
                    timeline_begins.push(*begin);
                }
            } else {
                timeline_begins.push(*begin);
            }
        }
        if !native_begins.is_empty() {
            self.native.began(&native_begins);
        }
        if !timeline_begins.is_empty() {
            self.timeline.began(&timeline_begins);
        }
    }

    fn animated_windows(&self) -> BTreeSet<WindowId> {
        let mut windows = self.timeline.animated_windows();
        windows.extend(self.native.animated_windows());
        windows
    }

    fn is_idle(&self) -> bool {
        self.timeline.is_idle() && self.native.is_idle()
    }

    fn advance(&mut self, delta_ms: u32) -> Vec<AnimationTick> {
        let mut ticks = Vec::new();
        // The landing request is due work: emit it before the timeline's
        // per-tick frames (ADR-0044 §3: one landing per loop boundary).
        if let Some(tick) = self.native.advance() {
            ticks.push(tick);
        }
        ticks.extend(self.timeline.advance(delta_ms));
        ticks
    }

    fn abandon(&mut self, window_id: WindowId) {
        self.native.abandon(window_id);
        self.timeline.abandon(window_id);
    }

    fn abandon_all(&mut self) {
        self.native.abandon_all();
        self.timeline.abandon_all();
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
    /// A window is owned by exactly one of the two state machines, so the
    /// first hit wins.
    fn interrupt(&mut self, window_id: WindowId) -> Option<TransitionInterruption> {
        self.native
            .interrupt(window_id)
            .or_else(|| self.timeline.interrupt(window_id))
    }

    fn take_over_for_follow(&mut self, window_id: WindowId) -> Option<FollowTakeover> {
        self.native
            .take_over_for_follow(window_id)
            .map(|origin| FollowTakeover { window_id, origin })
            .or_else(|| self.timeline.take_over_for_follow(window_id))
    }
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: spool_domain::DiagnosticsReporting,
{
    /// Advances every running layout transition one engine-loop tick
    /// (ADR-0041): presents each unfinished timeline's frame, lands the
    /// finished ones — two-leg write, then the cover leaves — and keeps the
    /// ResizeRequest suppression in step with the animating set.
    pub(crate) fn advance_transitions(&mut self) {
        let now = std::time::Instant::now();
        let delta_ms = self
            .last_transition_tick
            .map(|previous| {
                now.saturating_duration_since(previous)
                    .as_millis()
                    .min(u128::from(u32::MAX)) as u32
            })
            .unwrap_or(0);
        self.last_transition_tick = Some(now);
        self.advance_transitions_by(delta_ms);
    }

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

    /// The tick body with an explicit delta, so tests drive the timeline
    /// deterministically instead of waiting on the wall clock.
    pub(crate) fn advance_transitions_by(&mut self, delta_ms: u32) {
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
        for tick in self.presentation.advance(delta_ms) {
            if !tick.finished {
                self.standins
                    .present(tick.window_id, tick.rect, StandInContent::Snapshot(None));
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

#[cfg(test)]
mod tests {
    use super::{TimelineAnim, TransitionFrame, TransitionScheduler};
    use spool_domain::{
        LayoutEffect, LayoutPresentation, OffscreenCorner, PassFacts, PassOrigin,
        PresentationDecision, Rect, TransitionTimeline, WindowId,
    };

    fn window(id: u32) -> WindowId {
        WindowId(id)
    }

    fn pass(origin: PassOrigin, screen: Rect) -> PassFacts {
        PassFacts {
            origin,
            screen_bounds: screen,
            offscreen_corner: OffscreenCorner::BottomRight,
        }
    }

    /// Ticket 05's origin policy at the strategy (item #131 extends it): the
    /// command entries, Manual Reconcile, display reflow and removal reflows
    /// begin new animations; the event-driven move/resize reconcile, startup,
    /// rule moves and space-switch tails write instantly. A decision for an
    /// already-running window still holds or re-targets whatever the origin.
    #[test]
    fn only_animating_origins_begin_a_new_timeline() {
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let from = Rect::new(100.0, 100.0, 200.0, 200.0);
        let to = Rect::new(400.0, 100.0, 200.0, 200.0);
        let effect = LayoutEffect::PlaceRealWindow(to);
        let mut anim = TimelineAnim::new(TransitionScheduler::new(200));

        for origin in [
            PassOrigin::Command,
            PassOrigin::Reconcile,
            PassOrigin::DisplayReflow,
            PassOrigin::WindowGone,
        ] {
            assert_eq!(
                anim.decide(
                    WindowId(1),
                    effect,
                    Some(from),
                    &pass(origin, screen),
                    &spool_domain::PresentFrames::default(),
                ),
                PresentationDecision::Begin {
                    from,
                    running: false
                },
                "{origin:?} begins a new animation"
            );
        }
        // Every non-animating origin writes instantly: startup, the
        // event-driven move/resize reconcile, rule moves and space-switch
        // tails all report Background.
        let origin = PassOrigin::Background;
        assert_eq!(
            anim.decide(
                WindowId(1),
                effect,
                Some(from),
                &pass(origin, screen),
                &spool_domain::PresentFrames::default(),
            ),
            PresentationDecision::Write,
            "{origin:?} writes instantly"
        );
    }

    fn axis_value(rect: Rect, axis: &str) -> f64 {
        match axis {
            "x" => rect.origin.x,
            "y" => rect.origin.y,
            "width" => rect.size.width,
            "height" => rect.size.height,
            _ => unreachable!("unknown axis {axis}"),
        }
    }

    fn rects() -> (Rect, Rect) {
        (
            Rect::new(100.0, 200.0, 800.0, 600.0),
            Rect::new(300.0, 150.0, 400.0, 300.0),
        )
    }

    #[test]
    fn a_new_timeline_frames_monotonically_then_finishes_exactly_once() {
        let (from, to) = rects();
        let mut scheduler = TransitionScheduler::new(200);
        scheduler.begin(window(1), from, to);
        let mut previous = from;
        // 60 Hz: 3ms ticks, 67 ticks cover 201ms.
        for tick in 1..=67 {
            let frames = scheduler.advance(3);
            assert_eq!(frames.len(), 1, "tick {tick}");
            let frame = frames[0];
            assert_eq!(frame.window, window(1));
            let finished_expected = tick == 67;
            assert_eq!(frame.finished, finished_expected, "tick {tick}");
            for (before, now, target) in [
                (previous.origin.x, frame.rect.origin.x, to.origin.x),
                (previous.origin.y, frame.rect.origin.y, to.origin.y),
                (previous.size.width, frame.rect.size.width, to.size.width),
                (previous.size.height, frame.rect.size.height, to.size.height),
            ] {
                if target >= before {
                    assert!(now >= before, "regressed at tick {tick}");
                } else {
                    assert!(now <= before, "regressed at tick {tick}");
                }
            }
            previous = frame.rect;
        }
        assert_eq!(previous, to);
        assert!(!scheduler.windows().contains(&window(1)));
        assert!(scheduler.is_empty());
        // Finishing removes the timeline: the next tick presents nothing.
        assert!(scheduler.advance(3).is_empty());
    }

    #[test]
    fn the_final_frame_is_the_target_the_landing_writes() {
        let (from, to) = rects();
        let mut scheduler = TransitionScheduler::new(200);
        scheduler.begin(window(1), from, to);
        let frames = scheduler.advance(1000);
        assert_eq!(
            frames,
            vec![TransitionFrame {
                window: window(1),
                rect: to,
                finished: true,
            }]
        );
    }

    #[test]
    fn retargeting_redirects_from_current_progress_over_half_the_duration() {
        let (from, first_target) = rects();
        let second_target = Rect::new(500.0, 100.0, 200.0, 200.0);
        let mut scheduler = TransitionScheduler::new(200);
        scheduler.begin(window(1), from, first_target);
        scheduler.advance(50);
        // The progress the redirect continues from: where the old timeline
        // shows the stand-in at the retarget moment.
        let progress = TransitionTimeline::new(from, first_target, 200).frame_at(50);
        // The caller still passes the stale `from`; the redirect ignores it
        // and starts from the frame the timeline shows now.
        scheduler.begin(window(1), from, second_target);
        assert_eq!(
            scheduler.holds()[&window(1)].target,
            second_target,
            "the running timeline ends on the newest target"
        );
        // First frame after the retarget: it continues from `progress` toward
        // the new target — no jump back to `from`, no teleport to the target.
        let frames = scheduler.advance(1);
        assert_eq!(frames.len(), 1);
        assert!(!frames[0].finished);
        for axis in ["x", "y", "width", "height"] {
            let (before, now, target) = (
                axis_value(progress, axis),
                axis_value(frames[0].rect, axis),
                axis_value(second_target, axis),
            );
            let lower = before.min(target);
            let upper = before.max(target);
            assert!(
                now > lower && now < upper,
                "{axis} must continue from the progress at the retarget: {now}"
            );
        }
        // Half of 200ms (spec Q8): the redirected segment ends 100ms after
        // the retarget — not yet at 99ms, done at 100ms on the newest target.
        let frames = scheduler.advance(98);
        assert_eq!(frames.len(), 1);
        assert!(!frames[0].finished, "the redirected segment runs 100ms");
        let frames = scheduler.advance(1);
        assert_eq!(
            frames,
            vec![TransitionFrame {
                window: window(1),
                rect: second_target,
                finished: true,
            }]
        );
        assert!(scheduler.is_empty());
    }

    #[test]
    fn rapid_retargets_keep_converging_on_the_newest_target() {
        // Keyboard repeat: a retarget every 3ms tick, 30 in a row. The
        // animation never replays from its start and, once the commands stop,
        // lands on the last target within the redirected half duration.
        let (from, first_target) = rects();
        let mut scheduler = TransitionScheduler::new(200);
        scheduler.begin(window(1), from, first_target);
        let mut latest_target = first_target;
        for step in 0..30u32 {
            let frames = scheduler.advance(3);
            assert_eq!(frames.len(), 1, "tick {step}");
            let frame = frames[0];
            assert!(!frame.finished, "the storm must not outlive every segment");
            assert_ne!(frame.rect, from, "tick {step} replayed the start");
            for axis in ["x", "y", "width", "height"] {
                let (before, now, target) = (
                    axis_value(from, axis),
                    axis_value(frame.rect, axis),
                    axis_value(latest_target, axis),
                );
                if (before - target).abs() < f64::EPSILON {
                    assert_eq!(now, target, "{axis} left its target at tick {step}");
                } else {
                    let lower = before.min(target);
                    let upper = before.max(target);
                    assert!(
                        now > lower && now < upper,
                        "{axis} left the covered path at tick {step}: {now}"
                    );
                }
            }
            latest_target = Rect::new(500.0 + f64::from(step), 100.0, 200.0, 200.0);
            scheduler.begin(window(1), from, latest_target);
        }
        // Half of the full 200ms after the last retarget: converged.
        let frames = scheduler.advance(100);
        assert_eq!(frames.len(), 1);
        assert!(frames[0].finished);
        assert_eq!(frames[0].rect, latest_target);
        assert!(scheduler.is_empty());
    }

    #[test]
    fn every_animating_window_gets_one_frame_per_tick_in_id_order() {
        let (from, to) = rects();
        let mut scheduler = TransitionScheduler::new(200);
        scheduler.begin(window(3), from, to);
        scheduler.begin(window(1), from, to);
        scheduler.begin(window(2), from, to);
        let frames = scheduler.advance(200);
        assert_eq!(
            frames.iter().map(|frame| frame.window).collect::<Vec<_>>(),
            vec![window(1), window(2), window(3)]
        );
        assert!(frames.iter().all(|frame| frame.finished));
        assert!(scheduler.is_empty());
    }

    #[test]
    fn a_zero_duration_transition_finishes_on_its_first_tick() {
        let (from, to) = rects();
        let mut scheduler = TransitionScheduler::new(0);
        scheduler.begin(window(1), from, to);
        let frames = scheduler.advance(0);
        assert_eq!(frames.len(), 1);
        assert!(frames[0].finished);
        assert_eq!(frames[0].rect, to);
    }

    #[test]
    fn cancel_drops_the_timeline_without_a_finished_frame() {
        let (from, to) = rects();
        let mut scheduler = TransitionScheduler::new(200);
        scheduler.begin(window(1), from, to);
        scheduler.advance(100);
        scheduler.cancel(window(1));
        assert!(scheduler.advance(100).is_empty());
        assert!(!scheduler.windows().contains(&window(1)));
        assert!(!scheduler.holds().contains_key(&window(1)));
    }

    /// Ticket 06: an interrupted timeline is handed back instead of landing
    /// on the next tick — the newest target and the frame the window showed
    /// before the animation first covered it. A redirect keeps that origin:
    /// the restore point is the start of the whole episode, not an
    /// intermediate frame.
    #[test]
    fn interrupt_hands_back_the_newest_target_and_the_original_frame() {
        let (from, first_target) = rects();
        let second_target = Rect::new(500.0, 100.0, 200.0, 200.0);
        let mut scheduler = TransitionScheduler::new(200);
        scheduler.begin(window(1), from, first_target);
        scheduler.advance(50);
        scheduler.begin(window(1), from, second_target);

        let interruption = scheduler
            .interrupt(window(1))
            .expect("the timeline was running");
        assert_eq!(interruption.window_id, window(1));
        assert_eq!(
            interruption.origin, from,
            "the restore point is the pre-animation frame, kept across the redirect"
        );
        assert_eq!(interruption.target, second_target, "newest target wins");
        assert!(
            scheduler.advance(1000).is_empty(),
            "the interrupted timeline never lands through a tick"
        );
        assert!(scheduler.interrupt(window(1)).is_none(), "only once");
    }

    /// Ticket 07: the pointer's follow clock takes a running timeline over.
    /// The scheduler drops it without landing and hands back the frame the
    /// window showed before the animation first covered it — the frame a
    /// canceled gesture restores — even across a re-target.
    #[test]
    fn takeover_hands_back_the_pre_animation_frame_without_landing() {
        let (from, first_target) = rects();
        let second_target = Rect::new(500.0, 100.0, 200.0, 200.0);
        let mut scheduler = TransitionScheduler::new(200);
        scheduler.begin(window(1), from, first_target);
        scheduler.advance(50);
        scheduler.begin(window(1), from, second_target);

        assert_eq!(
            scheduler.take_over(window(1)),
            Some(from),
            "the hand-back is the pre-animation frame, not the current or target frame"
        );
        assert!(
            scheduler.advance(1000).is_empty(),
            "a taken-over timeline never lands through a tick"
        );
        assert!(scheduler.is_empty());
        assert_eq!(scheduler.take_over(window(1)), None, "only once");
    }

    #[test]
    fn queries_report_activity_and_the_current_target() {
        let (from, to) = rects();
        let mut scheduler = TransitionScheduler::new(200);
        assert!(scheduler.windows().is_empty());
        assert!(!scheduler.holds().contains_key(&window(1)));
        scheduler.begin(window(1), from, to);
        assert!(scheduler.windows().contains(&window(1)));
        let holds = scheduler.holds();
        assert_eq!(holds[&window(1)].target, to);
        assert_eq!(holds[&window(1)].current_rect, from);
        assert!(!holds.contains_key(&window(2)));
    }

    // Ticket 02 (ADR-0044 §1/§4): the WindowGone entry reroutes its survivor
    // refill to the direct-write path — one ordinary write with animation
    // intent, no stand-in, no park. The composite decides; these tests pin
    // the four-branch judgment at the strategy level.
    mod window_gone_direct_write {
        use super::super::CompositePresentation;
        use super::{pass, window};
        use spool_domain::{
            LayoutPresentation, PassFacts, PassOrigin, PresentFrames, PresentationBegin,
            PresentationDecision, Rect,
        };

        fn survivor_pass(screen: Rect) -> PassFacts {
            pass(PassOrigin::WindowGone, screen)
        }

        /// The survivor's target is disjoint from the still-present window's
        /// live frame: the target is accommodated, so the refill is one
        /// ordinary write with animation intent (ADR-0044 §1, “放得下”).
        #[test]
        fn a_disjoint_survivor_refill_direct_writes_with_animation_intent() {
            let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
            let from = Rect::new(400.0, 100.0, 200.0, 200.0);
            let to = Rect::new(100.0, 100.0, 200.0, 200.0);
            let effect = spool_domain::LayoutEffect::PlaceRealWindow(to);
            let mut anim = CompositePresentation::new(200);
            let present =
                PresentFrames::from_iter([(window(2), Rect::new(700.0, 500.0, 200.0, 200.0))]);

            assert_eq!(
                anim.decide(
                    window(1),
                    effect,
                    Some(from),
                    &survivor_pass(screen),
                    &present,
                ),
                PresentationDecision::WriteAnimated,
                "the accommodated refill writes once with animation intent"
            );
        }

        /// A command pass with the same geometry keeps the strategy that owns
        /// it: the timeline begins its own animation, it never direct-writes.
        #[test]
        fn other_origins_keep_their_own_strategy() {
            let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
            let from = Rect::new(400.0, 100.0, 200.0, 200.0);
            let to = Rect::new(100.0, 100.0, 200.0, 200.0);
            let effect = spool_domain::LayoutEffect::PlaceRealWindow(to);
            let mut anim = CompositePresentation::new(200);
            let present =
                PresentFrames::from_iter([(window(2), Rect::new(700.0, 500.0, 200.0, 200.0))]);

            assert_eq!(
                anim.decide(
                    window(1),
                    effect,
                    Some(from),
                    &pass(PassOrigin::Command, screen),
                    &present,
                ),
                PresentationDecision::Begin {
                    from,
                    running: false
                },
                "a command pass begins the timeline as before"
            );
        }

        /// The refill must not fight a running timeline: a held window keeps
        /// the timeline's retarget/hold semantics (the real window is parked
        /// behind its stand-in).
        #[test]
        fn a_held_window_stays_on_the_timeline() {
            let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
            let from = Rect::new(400.0, 100.0, 200.0, 200.0);
            let to = Rect::new(100.0, 100.0, 200.0, 200.0);
            let effect = spool_domain::LayoutEffect::PlaceRealWindow(to);
            let mut anim = CompositePresentation::new(200);
            anim.began(&[PresentationBegin {
                window_id: window(1),
                from,
                to,
            }]);
            let present =
                PresentFrames::from_iter([(window(2), Rect::new(700.0, 500.0, 200.0, 200.0))]);

            assert_eq!(
                anim.decide(
                    window(1),
                    effect,
                    Some(from),
                    &survivor_pass(screen),
                    &present,
                ),
                PresentationDecision::Hold,
                "a held window holds instead of direct-writing"
            );
        }

        /// The target overlapping a still-present window is NOT accommodated:
        /// the park path owns it (ticket 01's four-branch judgment), so the
        /// entry never direct-writes.
        #[test]
        fn an_overlapping_refill_does_not_direct_write() {
            let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
            let from = Rect::new(400.0, 100.0, 200.0, 200.0);
            let to = Rect::new(100.0, 100.0, 200.0, 200.0);
            let effect = spool_domain::LayoutEffect::PlaceRealWindow(to);
            let mut anim = CompositePresentation::new(200);
            let present =
                PresentFrames::from_iter([(window(2), Rect::new(150.0, 150.0, 200.0, 200.0))]);

            assert_eq!(
                anim.decide(
                    window(1),
                    effect,
                    Some(from),
                    &survivor_pass(screen),
                    &present,
                ),
                PresentationDecision::Begin {
                    from,
                    running: false
                },
                "the overlapped refill keeps the begin path (expansion period: the timeline)"
            );
        }

        /// An off-screen leg never animates: the park-path gate's on-screen
        /// rule applies to the direct write too (ADR-0044 §1).
        #[test]
        fn an_off_screen_refill_does_not_direct_write() {
            let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
            let from = Rect::new(400.0, 100.0, 200.0, 200.0);
            let to = Rect::new(-600.0, 100.0, 200.0, 200.0);
            let effect = spool_domain::LayoutEffect::PlaceRealWindow(to);
            let mut anim = CompositePresentation::new(200);
            let present = PresentFrames::default();

            assert_ne!(
                anim.decide(
                    window(1),
                    effect,
                    Some(from),
                    &survivor_pass(screen),
                    &present,
                ),
                PresentationDecision::WriteAnimated,
                "an off-screen leg stays instant"
            );
        }

        /// A survivor whose write leaves the screen bounds (the removal
        /// leg of its own convergence) keeps the legacy path: only the
        /// on-screen survivor refill direct-writes.
        #[test]
        fn an_off_screen_origin_frame_does_not_direct_write() {
            let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
            let from = Rect::new(-600.0, 100.0, 200.0, 200.0);
            let to = Rect::new(100.0, 100.0, 200.0, 200.0);
            let effect = spool_domain::LayoutEffect::PlaceRealWindow(to);
            let mut anim = CompositePresentation::new(200);
            let present = PresentFrames::default();

            assert_ne!(
                anim.decide(
                    window(1),
                    effect,
                    Some(from),
                    &survivor_pass(screen),
                    &present,
                ),
                PresentationDecision::WriteAnimated,
                "a return from off-screen stays on the legacy path"
            );
        }
    }
}
