//! The Frame Animation state: the in-flight timelines and the pacing clock.
//!
//! Two kinds of timeline share this state and its clock: the real windows'
//! frame writes (AX, ADR-0046) and the stand-in windows' frame writes (Spool's
//! own `NSWindow`, Item #155). One tick, one spec: each side holds its own
//! frame write budget, so the stand-in is never on a separate rhythm while its
//! writes still cannot starve the real window (Item #167).
//!
//! Pure data plus the pacing arithmetic — no ports, no writes. The engine host
//! implementation in the parent module owns the loop that drives this state.

use spool_domain::{
    DiagnosticLevel, FRAME_ANIMATION_DEFAULT_HZ, FrameAnimationSpec, LogicalWindowId,
    ORIGIN_TOLERANCE, Rect, SIZE_TOLERANCE, SpaceId, WindowId, frame_hz_after,
};
use std::collections::{BTreeMap, BTreeSet};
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

/// One stand-in's engine-driven frame timeline (ADR-0046 as amended by
/// Item #155). The stand-in is Spool's own window, so there is no AX write,
/// no end-check readback and no per-axis narrowing: one direct `setFrame`
/// per tick moves it, and the timeline ends exactly when the real windows'
/// timeline does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::engine_host) struct StandInFrameAnimation {
    pub(super) from: Rect,
    pub(super) to: Rect,
    pub(super) start: Instant,
    /// The last frame this engine wrote. A later retarget restarts from the
    /// cover's live frame instead, so this is bookkeeping for diagnostics.
    pub(super) last_written: Rect,
}

impl StandInFrameAnimation {
    pub(super) fn elapsed(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.start)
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

/// One class of failure that stops a window's timeline instead of letting it
/// spin (ADR-0046 §4, ticket 04). The variants are the three reasons a window
/// cannot animate; what they share is the degradation, not the cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::engine_host) enum FrameDegradation {
    /// The writer answered `WindowWriteError`: the window refuses the frame.
    WriteRefused,
    /// The write was accepted but the live frame stays short of the target
    /// through every bounded repair — the application's own size limits own
    /// the geometry.
    Clamped,
    /// The WindowServer frame cannot be read, so the end check cannot verify
    /// the landing.
    Unreadable,
}

/// A repeated degradation of the same class re-reports every this many
/// failures, so a window stuck in one class stays visible in the log without
/// a line per pass (AGENTS.md engineering rule 5: a suppressed failure still
/// has to surface eventually).
pub(in crate::engine_host) const DEGRADATION_REPEAT_REPORT_EVERY: u32 = 16;

impl FrameDegradation {
    /// The `reason` field value, stable for log readers and tests.
    pub(super) const fn reason(self) -> &'static str {
        match self {
            Self::WriteRefused => "write-refused",
            Self::Clamped => "clamped",
            Self::Unreadable => "unreadable",
        }
    }

    /// The severity of the one line this degradation reports.
    pub(super) const fn level(self) -> DiagnosticLevel {
        match self {
            Self::WriteRefused => DiagnosticLevel::Error,
            Self::Clamped | Self::Unreadable => DiagnosticLevel::Notice,
        }
    }
}

/// The last degradation of one window and how many times it has repeated
/// since the window last animated to its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::engine_host) struct DegradationEpisode {
    pub(in crate::engine_host) kind: FrameDegradation,
    pub(in crate::engine_host) repeats: u32,
}

/// The animator's whole state: the in-flight timelines and the pacing clock.
#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::engine_host) struct FrameAnimator {
    pub(super) animations: BTreeMap<WindowId, FrameAnimation>,
    /// The stand-in frame timelines, keyed by the engine window each one
    /// covers. They share `clock` with the real windows: one tick writes both
    /// sides of a seam.
    pub(super) stand_ins: BTreeMap<LogicalWindowId, StandInFrameAnimation>,
    pub(super) clock: FrameClock,
    /// The last degradation per window. A window whose timeline keeps failing
    /// reports its first failure of a class; the landing and the stop still
    /// happen every time, only the log line is deduplicated. A repeated
    /// failure of the same class re-reports on the
    /// [`DEGRADATION_REPEAT_REPORT_EVERY`] gate.
    pub(in crate::engine_host) degraded: BTreeMap<WindowId, DegradationEpisode>,
}

impl FrameAnimator {
    pub(in crate::engine_host) fn is_empty(&self) -> bool {
        self.animations.is_empty() && self.stand_ins.is_empty()
    }

    pub(in crate::engine_host) fn owns(&self, window_id: WindowId) -> bool {
        self.animations.contains_key(&window_id)
    }

    /// The windows whose frames the engine currently owns.
    #[cfg(test)]
    pub(in crate::engine_host) fn animated_windows(&self) -> std::collections::BTreeSet<WindowId> {
        self.animations.keys().copied().collect()
    }

    /// Record a window's degradation and answer how many repeats of the same
    /// class the report should carry: `Some(0)` for the first failure of this
    /// class, `Some(n)` for the gate every
    /// [`DEGRADATION_REPEAT_REPORT_EVERY`] repeats, `None` when the line is
    /// suppressed.
    pub(in crate::engine_host) fn note_degradation(
        &mut self,
        window_id: WindowId,
        degradation: FrameDegradation,
    ) -> Option<u32> {
        match self.degraded.get_mut(&window_id) {
            Some(episode) if episode.kind == degradation => {
                episode.repeats = episode.repeats.saturating_add(1);
                (episode.repeats % DEGRADATION_REPEAT_REPORT_EVERY == 0).then_some(episode.repeats)
            }
            _ => {
                self.degraded.insert(
                    window_id,
                    DegradationEpisode {
                        kind: degradation,
                        repeats: 0,
                    },
                );
                Some(0)
            }
        }
    }

    /// Drop the degradation episodes of windows that left management.
    pub(in crate::engine_host) fn retain_degradations(&mut self, keep: &BTreeSet<WindowId>) {
        self.degraded
            .retain(|window_id, _| keep.contains(window_id));
    }

    /// A window animated to its target again: the next failure of the same
    /// class is a new episode and reports once more.
    pub(in crate::engine_host) fn clear_degradation(&mut self, window_id: WindowId) {
        self.degraded.remove(&window_id);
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
