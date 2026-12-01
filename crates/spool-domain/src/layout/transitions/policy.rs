use super::super::effect::LayoutEffect;
use crate::{InstantPresentation, LayoutPresentation, Rect, WindowId};
use std::time::Duration;

/// The transition strategy selected for one window frame change.
///
/// `Instant` suppresses the target application's own frame animation (the
/// enhanced-UI guard) and is what every production layout write selects today.
/// `Animated` leaves the guard off so the application may interpolate the
/// move/resize; no production path constructs it since ticket 08 (ADR-0041
/// decision 5), and it stays as the write seam a future degraded policy could
/// select. A park, a restore, or any off-screen leg is always `Instant`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionKind {
    Instant,
    Animated,
}

/// The bounded reconciliation exemption window around an animation-intent
/// write (ticket 02, ADR-0044 §4). The application tweens the frame over its
/// measured bound — 0.27s at the slowest of the four spike apps (Ghostty,
/// Chrome, Safari, Finder; `.scratch/native-anim-spike/conclusions.md`) —
/// while its accessibility readback already reports the target, so every
/// geometry echo and Fix A's compositor cross-check inside this window are
/// absorbed instead of judged, and both resume when it expires. The value is
/// the measured upper bound plus margin for scheduling jitter and slower
/// machines. It is a reconciliation correctness envelope, not a user
/// preference: a fixed constant, deliberately not configuration.
pub const LAYOUT_TRANSITION_ECHO_EXEMPTION: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameTransition {
    pub from: Option<Rect>,
    pub to: Rect,
    pub kind: TransitionKind,
}

impl FrameTransition {
    /// The instant structural switch every production layout write reports.
    pub fn instant(from: Option<Rect>, to: Rect) -> Self {
        Self {
            from,
            to,
            kind: TransitionKind::Instant,
        }
    }
}

/// One window a settled pass handed to the transition layer (ADR-0041,
/// ticket 02). The daemon begins (or re-targets) this window's timeline and
/// presents every animated frame through the stand-in presenter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionBegin {
    pub window_id: WindowId,
    /// Where the animation starts: the live frame for a newly covered
    /// window, the stand-in's current rect for a re-targeted one.
    pub from: Rect,
    /// The target effect the landing writes once the timeline finishes.
    pub effect: LayoutEffect,
}

/// One running layout animation an external fact interrupted (ticket 06).
///
/// It lives here rather than beside [`LayoutPresentation`] on purpose: that
/// module's structural guard (ADR-0042 decision 3) forbids it from naming any
/// animation-machinery type, so the stateless `InstantPresentation` gains only
/// the no-op default of [`InterruptibleLayoutPresentation`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionInterruption {
    pub window_id: WindowId,
    /// The frame the real window showed before this animation first covered
    /// it, preserved across re-targets.
    pub origin: Rect,
    /// The newest target the interrupted animation would have landed on.
    pub target: Rect,
}

/// One running layout animation the pointer's follow clock takes over
/// (ticket 07).
///
/// The timeline leaves without landing: the Split Handle gesture owns the
/// [`LayoutPresentation`] plus the interrupt hand-back: a strategy that owns
/// timelines answers what the caller needs to resolve one of them before its
/// next tick — land on the newest target (ADR-0032, no rollback) or restore
/// the pre-animation frame when that write cannot be made. The default
/// answers `None`, so the stateless implementation carries no interruption
/// knowledge.
pub trait InterruptibleLayoutPresentation: LayoutPresentation {
    fn interrupt(&mut self, window_id: WindowId) -> Option<TransitionInterruption> {
        let _ = window_id;
        None
    }
}

impl InterruptibleLayoutPresentation for InstantPresentation {}
