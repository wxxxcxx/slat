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
    AnimationTick, DiagnosticEvent, DiagnosticLevel, FrameTransition, LayoutPassReport,
    LayoutPresentation, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus, PassFacts,
    PresentationBegin, PresentationDecision, Rect, StandInContent, TransitionHold, TransitionKind,
    TransitionTimeline, WindowId, WindowWriting, transition_decision,
};

use super::{EngineDesktop, EngineHost};

/// One window's active transition, stamped on the scheduler's clock.
struct ActiveTransition {
    timeline: TransitionTimeline,
    started_at_ms: u64,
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
        let (from, duration_ms) = match redirect_from {
            Some(current) => (current, self.duration_ms / 2),
            None => (from, self.duration_ms),
        };
        self.active.insert(
            window,
            ActiveTransition {
                timeline: TransitionTimeline::new(from, to, duration_ms),
                started_at_ms: self.clock_ms,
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
/// marks as animating (command entries, Manual Reconcile, display reflow); a
/// running one is held or redirected no matter where the pass came from.
pub(crate) struct TimelineAnim {
    scheduler: TransitionScheduler,
}

impl TimelineAnim {
    pub(crate) fn new(scheduler: TransitionScheduler) -> Self {
        Self { scheduler }
    }
}

impl LayoutPresentation for TimelineAnim {
    fn decide(
        &mut self,
        window_id: WindowId,
        effect: spool_domain::LayoutEffect,
        from: Option<Rect>,
        pass: &PassFacts,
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

    /// The tick body with an explicit delta, so tests drive the timeline
    /// deterministically instead of waiting on the wall clock.
    pub(crate) fn advance_transitions_by(&mut self, delta_ms: u32) {
        if !self.engine.effective_tiling_enabled() {
            self.cancel_running_transitions("tiling disabled");
            return;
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
                landed.push((tick.window_id, tick.rect));
            } else {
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
        self.presentation.abandon_all();
        self.standins
            .set_transition_resize_parking_suppressed(&BTreeSet::new());
        self.report_transition_diagnostic_reason("layout transitions cancelled", windows, reason);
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

    /// Ticket 05's origin policy at the strategy: the command entries, Manual
    /// Reconcile and display reflow begin new animations; startup,
    /// event-driven reconcile, rule moves and space-switch tails write
    /// instantly. A decision for an already-running window still holds or
    /// re-targets whatever the origin.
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
        ] {
            assert_eq!(
                anim.decide(WindowId(1), effect, Some(from), &pass(origin, screen)),
                PresentationDecision::Begin {
                    from,
                    running: false
                },
                "{origin:?} begins a new animation"
            );
        }
        // Every non-animating origin writes instantly: startup, event-driven
        // reconcile, rule moves and space-switch tails all report Background.
        let origin = PassOrigin::Background;
        assert_eq!(
            anim.decide(WindowId(1), effect, Some(from), &pass(origin, screen)),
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
}
