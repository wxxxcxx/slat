use super::*;

pub(super) const LAYOUT_GEOMETRY_ECHO_BURST: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy)]
pub(super) struct LayoutGeometryEcho {
    pub(super) suppress_until: Instant,
    /// The window this round was armed for. The map is keyed by it too; the
    /// copy makes the diagnostics name the write without a second lookup.
    pub(super) window: WindowId,
    /// Which write armed this round. A window can be written several times in
    /// one Loop, so the diagnostic says which write's echo was compared rather
    /// than only which window echoed.
    pub(super) generation: u64,
    pub(super) expects_moved: bool,
    pub(super) expects_resized: bool,
    /// The frame the write asked for. A geometry fact inside the burst is
    /// absorbed only when the WindowServer reports this frame within
    /// [`spool_domain::rectangles_within_tolerance`]; a different frame is a
    /// real change (owner decision: `.scratch/wm-research/
    /// window-management-comparison.md` §3.2 -- compare evidence, do not just
    /// trust the suppression window).
    pub(super) expected_frame: Option<Rect>,
    /// One absorbed fact per window per suppression round is reported; the
    /// rest of that round's echoes are folded into the same line. A layout
    /// pass can write many windows, and each write can echo back both a
    /// `Moved` and a `Resized`, so per-fact logging would flood the file.
    pub(super) diagnosed: bool,
    /// Ticket 02 (ADR-0044 §4): the write carried animation intent, so the
    /// application tweens the frame toward the written target over its
    /// measured bound (0.27s across Ghostty/Chrome/Safari/Finder). For the
    /// whole exemption window the echo absorbs expected facts WITHOUT judging
    /// the WindowServer frame — every intermediate frame IS the expectation.
    /// At expiry the echo falls out and Fix A's compositor cross-check judges
    /// the settled frame through the existing bounded retry.
    pub(super) exempt_tween: bool,
}

/// What one geometry fact means for the suppression round it arrived in.
#[derive(Debug, Clone, Copy)]
pub(super) enum EchoDecision {
    /// Not this round's echo: no entry, expired, or a fact kind the write did
    /// not expect. The fact stays a real change, as before.
    NotAnEcho,
    /// The round's echo, absorbed without a Dirty Mark. Frame evidence either
    /// matched the write, was never recorded, or was unreadable.
    Absorbed,
    /// The round's echo window, but the WindowServer frame contradicts the
    /// frame the write asked for. This is a real change.
    Mismatched { expected: Rect, observed: Rect },
}

impl LayoutGeometryEcho {
    /// The ordinary write's echo burst: an echo window just long enough to
    /// cover the write's own landing (100ms), with frame judgment on.
    pub(super) fn for_transition(
        now: Instant,
        window: WindowId,
        generation: u64,
        transition: spool_domain::FrameTransition,
    ) -> Option<Self> {
        Self::for_window(
            now,
            window,
            generation,
            transition,
            LAYOUT_GEOMETRY_ECHO_BURST,
            false,
        )
    }

    /// The animation-intent variant (ticket 02, ADR-0044 §4): the exemption
    /// window covers the tween's measured upper bound plus margin —
    /// [`spool_domain::LAYOUT_TRANSITION_ECHO_EXEMPTION`] — and expected
    /// facts are absorbed without frame judgment for its whole duration.
    pub(super) fn for_tween_transition(
        now: Instant,
        window: WindowId,
        generation: u64,
        transition: spool_domain::FrameTransition,
    ) -> Option<Self> {
        Self::for_window(
            now,
            window,
            generation,
            transition,
            spool_domain::LAYOUT_TRANSITION_ECHO_EXEMPTION,
            true,
        )
    }

    fn for_window(
        now: Instant,
        window: WindowId,
        generation: u64,
        transition: spool_domain::FrameTransition,
        suppression: Duration,
        exempt_tween: bool,
    ) -> Option<Self> {
        let (moved, resized) = transition
            .from
            .map(|from| {
                (
                    (from.origin.x - transition.to.origin.x).abs() > spool_domain::ORIGIN_TOLERANCE
                        || (from.origin.y - transition.to.origin.y).abs()
                            > spool_domain::ORIGIN_TOLERANCE,
                    (from.size.width - transition.to.size.width).abs()
                        > spool_domain::SIZE_TOLERANCE
                        || (from.size.height - transition.to.size.height).abs()
                            > spool_domain::SIZE_TOLERANCE,
                )
            })
            .unwrap_or((true, true));
        let echo = Self {
            suppress_until: now + suppression,
            window,
            generation,
            expects_moved: moved,
            expects_resized: resized,
            expected_frame: Some(transition.to),
            diagnosed: false,
            exempt_tween,
        };
        (moved || resized).then_some(echo)
    }

    pub(super) fn expects_fact(&self, change: WindowFactChange) -> bool {
        match change {
            WindowFactChange::Moved(_) => self.expects_moved,
            WindowFactChange::Resized(_) => self.expects_resized,
            _ => false,
        }
    }

    /// Decide a geometry fact against the frame the write asked for.
    ///
    /// `observed` is the WindowServer's frame for the window, read by the
    /// caller only when this round recorded an expectation. Missing evidence
    /// (no recorded target, or an adapter that cannot report the frame) is not
    /// proof of a user move, so it stays absorbed: swallowing one echo round is
    /// the conservative side, and the absorbed diagnostic says so.
    pub(super) fn decide(&self, change: WindowFactChange, observed: Option<Rect>) -> EchoDecision {
        if !self.expects_fact(change) {
            return EchoDecision::NotAnEcho;
        }
        // A tween-exempt round (ticket 02, ADR-0044 §4) absorbs the expected
        // fact without judging the frame: the application is mid-tween, so
        // every WindowServer frame short of the target is the expectation,
        // not a mismatch. The cross-check at expiry judges the settled frame.
        if self.exempt_tween {
            return EchoDecision::Absorbed;
        }
        match (self.expected_frame, observed) {
            (Some(expected), Some(observed))
                if !spool_domain::rectangles_within_tolerance(expected, observed) =>
            {
                EchoDecision::Mismatched { expected, observed }
            }
            _ => EchoDecision::Absorbed,
        }
    }

    pub(super) fn for_floating_move(
        now: Instant,
        window: WindowId,
        generation: u64,
        expected: Rect,
    ) -> Self {
        Self {
            suppress_until: now + LAYOUT_GEOMETRY_ECHO_BURST,
            window,
            generation,
            expects_moved: true,
            expects_resized: true,
            expected_frame: Some(expected),
            diagnosed: false,
            exempt_tween: false,
        }
    }
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(super) fn next_layout_echo_generation(&mut self) -> u64 {
        self.layout_echo_generation = self.layout_echo_generation.wrapping_add(1);
        self.layout_echo_generation
    }

    pub(super) fn arm_layout_echoes(&mut self, report: &LayoutPassReport) {
        let now = Instant::now();
        for result in report
            .window_results
            .iter()
            .filter(|result| matches!(result.status, LayoutWindowStatus::Written(_)))
        {
            let generation = self.next_layout_echo_generation();
            // An animation-intent write (ticket 02, ADR-0044 §4) arms the
            // tween exemption instead of the landing burst: the application
            // tweens the frame over the measured bound, so expected facts are
            // absorbed without frame judgment until the window expires.
            let echo = if result.transition.kind == spool_domain::TransitionKind::Animated {
                LayoutGeometryEcho::for_tween_transition(
                    now,
                    result.window_id,
                    generation,
                    result.transition,
                )
            } else {
                LayoutGeometryEcho::for_transition(
                    now,
                    result.window_id,
                    generation,
                    result.transition,
                )
            };
            if let Some(echo) = echo {
                self.layout_geometry_echoes.insert(result.window_id, echo);
            }
        }
    }
}
