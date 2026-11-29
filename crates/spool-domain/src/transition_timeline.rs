//! Layout-transition timeline interpolation (ADR-0041).
//!
//! Pure values only. The daemon's presentation scheduler owns which windows
//! have an active timeline and advances it on engine loop ticks; this module
//! only answers what rect a from→to transition shows at a given elapsed time.
//! Easing is fixed ease-out (spec Q6) — it is deliberately not configurable.

use crate::geometry::Rect;

/// Fixed ease-out cubic: fast departure, gentle arrival.
///
/// Monotonically non-decreasing over `[0, 1]` with exact endpoints; inputs
/// outside the unit range clamp to it.
pub fn ease_out(progress: f64) -> f64 {
    let progress = progress.clamp(0.0, 1.0);
    1.0 - (1.0 - progress).powi(3)
}

/// A from→to frame transition of a fixed duration, evaluated with ease-out.
///
/// The value is immutable; retargeting replaces the whole timeline rather
/// than mutating it (ADR-0032: newer facts win, no rollback).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionTimeline {
    from: Rect,
    to: Rect,
    duration_ms: u32,
}

impl TransitionTimeline {
    pub const fn new(from: Rect, to: Rect, duration_ms: u32) -> Self {
        Self {
            from,
            to,
            duration_ms,
        }
    }

    pub const fn from(&self) -> Rect {
        self.from
    }

    pub const fn to(&self) -> Rect {
        self.to
    }

    pub const fn duration_ms(&self) -> u32 {
        self.duration_ms
    }

    /// The rect the transition shows `elapsed_ms` after its start.
    ///
    /// Elapsed is clamped to the timeline: at the start this is exactly
    /// `from`, at and past `duration_ms` exactly `to`. A zero-duration
    /// timeline is instant — always `to` — because there is nothing to
    /// interpolate.
    pub fn frame_at(&self, elapsed_ms: u32) -> Rect {
        if self.duration_ms == 0 || elapsed_ms >= self.duration_ms {
            return self.to;
        }
        if elapsed_ms == 0 {
            return self.from;
        }
        let progress = f64::from(elapsed_ms) / f64::from(self.duration_ms);
        self.lerp(ease_out(progress))
    }

    fn lerp(&self, eased: f64) -> Rect {
        let approach = |from: f64, to: f64| from + (to - from) * eased;
        Rect::new(
            approach(self.from.origin.x, self.to.origin.x),
            approach(self.from.origin.y, self.to.origin.y),
            approach(self.from.size.width, self.to.size.width),
            approach(self.from.size.height, self.to.size.height),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{TransitionTimeline, ease_out};
    use crate::Rect;

    /// A move-and-shrink transition: every component changes, one upward and
    /// one downward, so monotonicity is checked in both directions.
    fn timeline() -> TransitionTimeline {
        TransitionTimeline::new(
            Rect::new(100.0, 200.0, 800.0, 600.0),
            Rect::new(300.0, 150.0, 400.0, 300.0),
            200,
        )
    }

    #[test]
    fn endpoints_are_exact() {
        let timeline = timeline();
        assert_eq!(timeline.frame_at(0), timeline.from());
        assert_eq!(timeline.frame_at(timeline.duration_ms()), timeline.to());
    }

    #[test]
    fn elapsed_beyond_the_duration_clamps_to_the_target() {
        let timeline = timeline();
        assert_eq!(timeline.frame_at(u32::MAX), timeline.to());
    }

    #[test]
    fn frames_advance_monotonically_toward_the_target_at_60hz() {
        // 200 ms sampled at 60 Hz: ~3.33 ms per tick, 60 samples plus the end.
        // The source rect moves right and shrinks, so each component must
        // never step away from its target.
        let timeline = timeline();
        let tick_ms = 200.0 / 60.0;
        let mut previous = [timeline.from().origin.x, timeline.from().origin.y];
        let mut previous_size = [timeline.from().size.width, timeline.from().size.height];
        for tick in 1..=60u32 {
            let elapsed = ((tick as f64 * tick_ms).round() as u32).min(timeline.duration_ms());
            let frame = timeline.frame_at(elapsed);
            let axes = [
                (previous[0], frame.origin.x, timeline.to().origin.x),
                (previous[1], frame.origin.y, timeline.to().origin.y),
                (previous_size[0], frame.size.width, timeline.to().size.width),
                (
                    previous_size[1],
                    frame.size.height,
                    timeline.to().size.height,
                ),
            ];
            for (axis, (before, now, target)) in ["x", "y", "width", "height"].iter().zip(axes) {
                if target >= before {
                    assert!(now >= before, "{axis} regressed at tick {tick}");
                } else {
                    assert!(now <= before, "{axis} regressed at tick {tick}");
                }
            }
            previous = [frame.origin.x, frame.origin.y];
            previous_size = [frame.size.width, frame.size.height];
        }
        assert_eq!(timeline.frame_at(timeline.duration_ms()), timeline.to());
    }

    #[test]
    fn every_frame_stays_between_the_endpoints() {
        let timeline = timeline();
        for tick in 0..=200u32 {
            let frame = timeline.frame_at(tick);
            assert!(frame.origin.x >= 100.0 && frame.origin.x <= 300.0);
            assert!(frame.origin.y >= 150.0 && frame.origin.y <= 200.0);
            assert!(frame.size.width >= 400.0 && frame.size.width <= 800.0);
            assert!(frame.size.height >= 300.0 && frame.size.height <= 600.0);
        }
    }

    #[test]
    fn ease_out_has_exact_endpoints_leads_linear_and_never_regresses() {
        assert_eq!(ease_out(0.0), 0.0);
        assert_eq!(ease_out(1.0), 1.0);
        assert_eq!(ease_out(-0.5), 0.0);
        assert_eq!(ease_out(1.5), 1.0);
        assert!(ease_out(0.5) > 0.5, "ease-out must lead the linear curve");
        let mut previous = 0.0;
        for step in 1..=100 {
            let eased = ease_out(step as f64 / 100.0);
            assert!(eased >= previous, "ease_out regressed at step {step}");
            previous = eased;
        }
    }

    #[test]
    fn a_zero_duration_timeline_is_instant() {
        let timeline = TransitionTimeline::new(
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Rect::new(50.0, 50.0, 20.0, 20.0),
            0,
        );
        assert_eq!(timeline.frame_at(0), timeline.to());
        assert_eq!(timeline.frame_at(1), timeline.to());
    }

    #[test]
    fn a_stationary_timeline_stays_put() {
        let rect = Rect::new(40.0, 60.0, 300.0, 200.0);
        let timeline = TransitionTimeline::new(rect, rect, 200);
        for tick in 0..=200u32 {
            assert_eq!(timeline.frame_at(tick), rect);
        }
    }
}
