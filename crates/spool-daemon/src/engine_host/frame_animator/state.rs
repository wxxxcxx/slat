//! The Frame Animation state: the stand-in timelines and the pacing clock.
//!
//! Only Spool-owned stand-in windows move on this timeline (Item #196 ticket
//! 03 removed the real-window AX track). Pure data plus pacing arithmetic —
//! no ports, no writes.

use spool_domain::{
    FRAME_ANIMATION_DEFAULT_HZ, FrameAnimationSpec, LogicalWindowId, ORIGIN_TOLERANCE, Rect,
    SIZE_TOLERANCE, frame_hz_after,
};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// The clock and the rate ladder one run of the animator carries.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::engine_host) struct FrameClock {
    pub(super) hz: u32,
    pub(super) last_emit: Option<Instant>,
    pub(super) last_cost: Option<Duration>,
    pub(super) over_budget_streak: u32,
    pub(super) headroom_streak: u32,
    pub(super) cursor: usize,
}

impl Default for FrameClock {
    fn default() -> Self {
        Self {
            hz: FRAME_ANIMATION_DEFAULT_HZ,
            last_emit: None,
            last_cost: None,
            over_budget_streak: 0,
            headroom_streak: 0,
            cursor: 0,
        }
    }
}

/// One stand-in's engine-driven frame timeline. The stand-in is Spool's own
/// window: one direct `setFrame` per tick moves it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::engine_host) struct StandInFrameAnimation {
    pub(super) from: Rect,
    pub(super) to: Rect,
    pub(super) start: Instant,
    pub(super) last_written: Rect,
}

impl StandInFrameAnimation {
    pub(super) fn elapsed(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.start)
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn origin_frame(&self) -> Rect {
        self.from
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn target_frame(&self) -> Rect {
        self.to
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn last_written_frame(&self) -> Rect {
        self.last_written
    }
}

/// The animator's whole state: the stand-in timelines and the pacing clock.
#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::engine_host) struct FrameAnimator {
    pub(super) stand_ins: BTreeMap<LogicalWindowId, StandInFrameAnimation>,
    pub(super) clock: FrameClock,
}

impl FrameAnimator {
    pub(in crate::engine_host) fn is_empty(&self) -> bool {
        self.stand_ins.is_empty()
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn owns(&self, window_id: spool_domain::WindowId) -> bool {
        self.stand_ins
            .contains_key(&LogicalWindowId(u64::from(window_id.0)))
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn animated_windows(
        &self,
    ) -> std::collections::BTreeSet<spool_domain::WindowId> {
        self.stand_ins
            .keys()
            .filter_map(|id| u32::try_from(id.0).ok().map(spool_domain::WindowId))
            .collect()
    }

    /// Whether a frame is due at `now` for the current rate.
    pub(super) fn frame_due(&self, spec: &FrameAnimationSpec, now: Instant) -> bool {
        match self.clock.last_emit {
            None => true,
            Some(last) => now.saturating_duration_since(last) >= spec.interval(self.clock.hz),
        }
    }

    /// Record one frame's measured write cost and adjust the rate ladder.
    pub(super) fn record_frame(
        &mut self,
        spec: &FrameAnimationSpec,
        now: Instant,
        cost: Duration,
        ceiling: u32,
    ) {
        let interval = spec.interval(self.clock.hz);
        if cost > interval {
            self.clock.over_budget_streak = self.clock.over_budget_streak.saturating_add(1);
            self.clock.headroom_streak = 0;
        } else if cost * 2 < interval {
            self.clock.headroom_streak = self.clock.headroom_streak.saturating_add(1);
            self.clock.over_budget_streak = 0;
        } else {
            self.clock.over_budget_streak = 0;
            self.clock.headroom_streak = 0;
        }
        self.clock.hz = frame_hz_after(
            spec,
            self.clock.hz,
            self.clock.over_budget_streak,
            self.clock.headroom_streak,
            ceiling,
        );
        self.clock.last_emit = Some(now);
        self.clock.last_cost = Some(cost);
    }
}

/// Whether two frames agree within the layout tolerances.
pub(super) fn frames_agree(left: Rect, right: Rect) -> bool {
    (left.origin.x - right.origin.x).abs() <= ORIGIN_TOLERANCE
        && (left.origin.y - right.origin.y).abs() <= ORIGIN_TOLERANCE
        && (left.size.width - right.size.width).abs() <= SIZE_TOLERANCE
        && (left.size.height - right.size.height).abs() <= SIZE_TOLERANCE
}
