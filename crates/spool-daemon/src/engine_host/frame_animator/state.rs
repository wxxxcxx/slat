//! The Frame Animation state: the in-flight timelines and the pacing clock.
//!
//! Pure data plus the pacing arithmetic — no ports, no writes. The engine host
//! implementation in the parent module owns the loop that drives this state.

use spool_domain::{
    FRAME_ANIMATION_DEFAULT_HZ, FrameAnimationSpec, ORIGIN_TOLERANCE, Rect, SIZE_TOLERANCE,
    SpaceId, WindowId, frame_hz_after,
};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// The clock and the rate ladder one run of the animator carries. The measured
/// write cost of the last frame drives both the next frame's window budget and
/// the rate ladder.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::engine_host) struct FrameClock {
    pub(super) hz: u32,
    pub(super) last_emit: Option<Instant>,
    pub(super) last_cost: Option<Duration>,
    pub(super) over_budget_streak: u32,
    pub(super) headroom_streak: u32,
    /// Where the next frame's budget starts in window order: a frame that
    /// cannot write every window continues with the first window it skipped,
    /// so a three-window backlog is spread over two frames instead of starving
    /// the last window.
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

/// One window's in-flight timeline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::engine_host) struct FrameAnimation {
    pub(super) space_id: Option<SpaceId>,
    pub(super) from: Rect,
    pub(super) to: Rect,
    pub(super) start: Instant,
    pub(super) interactive: bool,
    /// The last frame this engine wrote (verified start of the next write).
    pub(super) last_written: Rect,
    /// End-check rewrites already spent.
    pub(super) verify_attempts: u8,
    /// The fallback continuation: a target a later pass asked for while the
    /// window's visual frame was unreadable. The current segment finishes
    /// and the queued one starts from its landing frame (ticket 03's
    /// degradation). A readable visual frame retargets in place instead.
    pub(super) queued_target: Option<Rect>,
    /// Whether the unreadable-visual-frame degradation was reported for this
    /// segment, so the diagnostic stays bounded (one per segment, not one per
    /// retarget attempt).
    pub(super) fallback_reported: bool,
}

impl FrameAnimation {
    pub(super) fn elapsed(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.start)
    }

    /// Test seam: the target queued behind the current segment.
    #[cfg(test)]
    pub(in crate::engine_host) fn queued_target(&self) -> Option<Rect> {
        self.queued_target
    }

    /// Test seam: whether the unreadable-visual-frame fallback was reported.
    #[cfg(test)]
    pub(in crate::engine_host) fn fallback_reported(&self) -> bool {
        self.fallback_reported
    }

    /// Test seam: the segment's start frame.
    #[cfg(test)]
    pub(in crate::engine_host) fn origin_frame(&self) -> Rect {
        self.from
    }

    /// Test seam: the segment's target frame.
    #[cfg(test)]
    pub(in crate::engine_host) fn target_frame(&self) -> Rect {
        self.to
    }
}

/// The animator's whole state: the in-flight timelines and the pacing clock.
#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::engine_host) struct FrameAnimator {
    pub(super) animations: BTreeMap<WindowId, FrameAnimation>,
    pub(super) clock: FrameClock,
}

impl FrameAnimator {
    pub(in crate::engine_host) fn is_empty(&self) -> bool {
        self.animations.is_empty()
    }

    pub(in crate::engine_host) fn owns(&self, window_id: WindowId) -> bool {
        self.animations.contains_key(&window_id)
    }

    /// The windows whose frames the engine currently owns.
    #[cfg(test)]
    pub(in crate::engine_host) fn animated_windows(&self) -> std::collections::BTreeSet<WindowId> {
        self.animations.keys().copied().collect()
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
