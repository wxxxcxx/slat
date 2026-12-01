use super::super::effect::LayoutEffect;
use crate::{InstantPresentation, LayoutPresentation, PresentationDecision, Rect, WindowId};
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

/// Converts a window's current fact and target frame into the transition that
/// layout reports. Both production implementations report
/// `TransitionKind::Instant`; the trait stays as the seam a future degraded
/// policy could use to select `Animated`.
pub trait TransitionPolicy {
    fn transition(&self, from: Option<Rect>, to: Rect) -> FrameTransition;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct InstantTransition;

impl TransitionPolicy for InstantTransition {
    fn transition(&self, from: Option<Rect>, to: Rect) -> FrameTransition {
        FrameTransition {
            from,
            to,
            kind: TransitionKind::Instant,
        }
    }
}

/// The tiled path's named presentation policy.
///
/// Before ticket 08 an on-screen real→real change could leave the target
/// application's own frame animation on (`TransitionKind::Animated`) so the
/// application interpolated the move. That branch is retired (ADR-0041
/// decision 5, owner Q1): every layout change is carried by the stand-in
/// layer, so a tiled write is always instant even when both endpoints lie
/// fully inside the display and `windowFrameAnimation` is on. Park, restore
/// and proxy reveals keep their historical no-flash instant contract
/// (ADR-0021).
///
/// The type stays as the tiled path's named seam. `WindowWriting::place_animated`
/// remains for Floating Move (which writes through it directly), and
/// `TransitionKind::Animated` plus the `write_effect` branch remain as the
/// write seam a future degraded path could select.
#[derive(Debug, Clone, Copy, Default)]
pub struct OnScreenTransitionPolicy;

impl OnScreenTransitionPolicy {
    pub fn new() -> Self {
        Self
    }
}

impl TransitionPolicy for OnScreenTransitionPolicy {
    fn transition(&self, from: Option<Rect>, to: Rect) -> FrameTransition {
        InstantTransition.transition(from, to)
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

/// What one already-animating window contributes to the next settled pass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionHold {
    /// The rect the window's stand-in shows at this tick.
    pub current_rect: Rect,
    /// The rect the running timeline ends on.
    pub target: Rect,
}

/// The transition mechanism's decision body (ADR-0042): how one changed
/// window is presented under the daemon's `TimelineAnim` strategy. The
/// branches are the pre-strategy decision verbatim — the `TimelineAnim`
/// implementation derives `may_begin` from the pass origin and looks the
/// hold up in its own scheduler; the `InstantPresentation` strategy never
/// reaches here, which is what makes an off switch structurally off.
pub fn transition_decision(
    effect: LayoutEffect,
    transition_from: Option<Rect>,
    hold: Option<TransitionHold>,
    may_begin: bool,
    screen_bounds: Rect,
) -> PresentationDecision {
    let LayoutEffect::PlaceRealWindow(to) = effect else {
        // A park or proxy effect is its own presentation state with its own
        // cover-first semantics (`prepare_effect`); it never tweens.
        return PresentationDecision::Write;
    };
    if let Some(hold) = hold {
        if hold.target == to {
            PresentationDecision::Hold
        } else {
            PresentationDecision::Begin {
                from: hold.current_rect,
                running: true,
            }
        }
    } else {
        // App-side frame animation is retired (ticket 08, ADR-0041 decision
        // 5), so the only animation this transition can join is the stand-in
        // timeline owned by `layoutTransitionAnimation`. The tiled write path
        // is unconditionally instant, so the remaining gate is whether that
        // stand-in timeline may begin on-screen.
        let on_screen = |frame: Rect| crate::restore::frame_is_visible(frame, &[screen_bounds]);
        // Invariant: `transition_from.is_some_and(on_screen)` in the branch
        // condition guarantees `transition_from` is `Some` inside it.
        #[allow(clippy::unwrap_used)]
        if may_begin && on_screen(to) && transition_from.is_some_and(on_screen) {
            PresentationDecision::Begin {
                from: transition_from.unwrap(),
                running: false,
            }
        } else {
            PresentationDecision::Write
        }
    }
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
