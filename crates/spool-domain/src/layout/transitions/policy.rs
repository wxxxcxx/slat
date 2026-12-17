use crate::{InstantPresentation, LayoutPresentation, LogicalWindowId, Rect};
use std::time::Duration;

/// The transition strategy selected for one window frame change.
///
/// Both kinds suppress the target application's own frame animation — the
/// enhanced-UI guard — because the engine writes every frame itself; the
/// difference is the scope, not the guard: `Instant` writes one frame and
/// restores inside that one write, while `Animated` holds the suppression open
/// for the whole timeline (ADR-0046 §5, Item #166). Tiled settled writes select
/// it through
/// `NativeAnim` when the configuration allows animation and the whole leg stays
/// on one display, and a Maximize entry/exit selects it through the same three
/// conditions for its target (ADR-0044 §5). A park, a restore, a proxy, or any
/// off-screen leg is always `Instant` (ADR-0041 decision 5).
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

/// The one rule no pass may override (ADR-0044 §1/§5): a write that touches
/// off screen is `Instant`, whatever the caller intended.
///
/// Two legs are the reason:
///
/// - **the park leg** (`to` is the offscreen park rect): the real window leaves
///   the display, so there is no visible motion to tween — and an application's
///   tween of that jump would be a visible slide across the display edge;
/// - **the unpack landing** (`from` is the offscreen park and `to` is visible):
///   the endpoint identity switch happens after the stand-in flight already
///   carried the visible motion, so the real window must appear at the endpoint,
///   never glide in from outside the display.
///
/// Every other visible-to-visible leg keeps the caller's policy: the
/// configuration switches and the window's own size limits are still the only
/// things that may grant an animation (ADR-0044 §1, ADR-0046 §1). Shared
/// landings and the transient Maximize passes all run their transition through
/// this function, so the rule lives in one place instead of once per call site.
pub fn write_transition_kind(
    intended: TransitionKind,
    from: Option<Rect>,
    to: Rect,
    screen_bounds: Rect,
) -> TransitionKind {
    if intended == TransitionKind::Instant {
        return TransitionKind::Instant;
    }
    let visible = |frame: Rect| crate::frame_is_visible(frame, &[screen_bounds]);
    if !visible(to) || !from.is_some_and(visible) {
        return TransitionKind::Instant;
    }
    TransitionKind::Animated
}

/// One running layout animation an external fact interrupted (ticket 06).
///
/// It lives here rather than beside [`LayoutPresentation`] on purpose: that
/// module's structural guard (ADR-0042 decision 3) forbids it from naming any
/// animation-machinery type, so the stateless `InstantPresentation` gains only
/// the no-op default of [`InterruptibleLayoutPresentation`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionInterruption {
    pub window_id: LogicalWindowId,
    /// The frame the real window showed before this animation first covered
    /// it, preserved across re-targets.
    pub origin: Rect,
    /// The newest target the interrupted animation would have landed on.
    pub target: Rect,
    /// The real window's landing frame for this interruption. `None` when the
    /// animation only moved a resident stand-in cover: the visible target is
    /// then the cover's proxy rect, and the real window stays at its
    /// offscreen park — the two frames are separate (ADR-0044 §3, 2026-12-04
    /// Amendment).
    pub landing: Option<Rect>,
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
    fn interrupt(&mut self, window_id: LogicalWindowId) -> Option<TransitionInterruption> {
        let _ = window_id;
        None
    }
}

impl InterruptibleLayoutPresentation for InstantPresentation {}
