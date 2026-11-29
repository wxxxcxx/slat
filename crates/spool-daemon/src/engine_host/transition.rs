//! Per-window layout-transition timelines advanced by the engine loop tick
//! (ADR-0041, ticket 02: begin and play to the end only).
//!
//! The scheduler owns no ports and reads no live facts: the layout path hands
//! it from/to rects, the engine loop advances the millisecond clock once per
//! tick, and the caller presents the returned frames through the stand-in
//! presenter. Redirecting a running timeline from its current progress is
//! ticket 03; beginning over a running timeline restarts it toward the latest
//! target so the eventual landing always matches the newest layout.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use spool_domain::{
    DiagnosticEvent, DiagnosticLevel, FrameTransition, LayoutPassReport, LayoutWindowReason,
    LayoutWindowReport, LayoutWindowStatus, Rect, StandInContent, TransitionHold, TransitionKind,
    TransitionTimeline, WindowId, WindowWriting,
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
    /// clock. A window that is already animating restarts the full timeline
    /// from `from`; that keeps the landing on the latest target until ticket
    /// 03 replaces the restart with a redirect from current progress.
    pub fn begin(&mut self, window: WindowId, from: Rect, to: Rect) {
        self.active.insert(
            window,
            ActiveTransition {
                timeline: TransitionTimeline::new(from, to, self.duration_ms),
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
        if self.transition_scheduler.is_empty() {
            return;
        }
        let mut landed = Vec::new();
        let mut retained = Vec::new();
        for frame in self.transition_scheduler.advance(delta_ms) {
            if !frame.finished {
                self.standins
                    .present(frame.window, frame.rect, StandInContent::Snapshot(None));
                continue;
            }
            let Some(display) = self.target_display() else {
                // No readable display: the landing cannot prove an on-screen
                // rect. Drop the timeline; the cover stays and reconcile
                // converges (ADR-0032: no rollback to the pre-animation frame).
                self.transition_scheduler.cancel(frame.window);
                retained.push(frame.window);
                continue;
            };
            let Some(space) = self.engine.window_space(frame.window) else {
                // The window left every Known Space mid-animation: external
                // facts won, the timeline goes without a landing.
                self.transition_scheduler.cancel(frame.window);
                retained.push(frame.window);
                continue;
            };
            let offscreen_corner = self.engine.offscreen_corner();
            let landed_ok = self.engine.land_transition_window(
                space,
                frame.window,
                frame.rect,
                display.visible_frame,
                offscreen_corner,
                &self.writer,
                &self.desktop_diagnostics,
                self.standins.as_mut(),
            );
            if landed_ok {
                landed.push((frame.window, frame.rect));
            } else {
                retained.push(frame.window);
            }
        }
        self.standins
            .set_transition_resize_parking_suppressed(&self.transition_scheduler.windows());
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
        if self.transition_scheduler.is_empty() {
            return;
        }
        let windows = self.transition_scheduler.windows();
        self.transition_scheduler.cancel_all();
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
    use super::{TransitionFrame, TransitionScheduler};
    use spool_domain::{Rect, WindowId};

    fn window(id: u32) -> WindowId {
        WindowId(id)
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
    fn beginning_over_a_running_timeline_restarts_toward_the_latest_target() {
        let (from, _) = rects();
        let second_target = Rect::new(500.0, 100.0, 200.0, 200.0);
        let mut scheduler = TransitionScheduler::new(200);
        scheduler.begin(window(1), from, rects().1);
        scheduler.advance(50);
        scheduler.begin(window(1), from, second_target);
        assert_eq!(
            scheduler.holds()[&window(1)].target,
            second_target,
            "the running timeline ends on the newest target"
        );
        let frames = scheduler.advance(200);
        assert_eq!(frames.len(), 1);
        assert!(frames[0].finished);
        assert_eq!(frames[0].rect, second_target);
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
