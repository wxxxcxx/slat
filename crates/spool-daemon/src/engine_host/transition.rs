//! Per-window layout-transition timelines advanced by the engine loop tick
//! (ADR-0041, ticket 02: begin and play to the end only).
//!
//! The scheduler owns no ports and reads no live facts: the layout path hands
//! it from/to rects, the engine loop advances the millisecond clock once per
//! tick, and the caller presents the returned frames through the stand-in
//! presenter. Redirecting a running timeline from its current progress is
//! ticket 03; beginning over a running timeline restarts it toward the latest
//! target so the eventual landing always matches the newest layout.

use std::collections::HashMap;

use spool_domain::{Rect, TransitionTimeline, WindowId};

/// One window's active transition, stamped on the scheduler's clock.
#[allow(dead_code)]
struct ActiveTransition {
    timeline: TransitionTimeline,
    started_at_ms: u64,
}

/// A frame the scheduler wants presented on this tick.
#[allow(dead_code)]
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
// The layout path wires this in once ticket 01's settled diff lands; until
// then only the tests below exercise it (ticket 02, coordinator sequencing).
#[allow(dead_code)]
pub struct TransitionScheduler {
    duration_ms: u32,
    clock_ms: u64,
    active: HashMap<WindowId, ActiveTransition>,
}

#[allow(dead_code)]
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

    /// Whether `window` is animating. Every animating window suppresses the
    /// aspect-drift ResizeRequest parking linkage until it finishes.
    pub fn is_active(&self, window: WindowId) -> bool {
        self.active.contains_key(&window)
    }

    /// The rect `window`'s transition lands on — always the latest target.
    pub fn target(&self, window: WindowId) -> Option<Rect> {
        self.active.get(&window).map(|active| active.timeline.to())
    }

    /// Drop `window`'s timeline without landing: external facts won (the
    /// window disappeared mid-animation), the reconcile convergence path
    /// takes over from here.
    pub fn cancel(&mut self, window: WindowId) {
        self.active.remove(&window);
    }

    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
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
        assert!(!scheduler.is_active(window(1)));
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
        assert_eq!(scheduler.target(window(1)), Some(second_target));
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
        assert!(!scheduler.is_active(window(1)));
        assert_eq!(scheduler.target(window(1)), None);
    }

    #[test]
    fn queries_report_activity_and_the_current_target() {
        let (from, to) = rects();
        let mut scheduler = TransitionScheduler::new(200);
        assert!(!scheduler.is_active(window(1)));
        assert_eq!(scheduler.target(window(1)), None);
        scheduler.begin(window(1), from, to);
        assert!(scheduler.is_active(window(1)));
        assert_eq!(scheduler.target(window(1)), Some(to));
        assert_eq!(scheduler.target(window(2)), None);
    }
}
