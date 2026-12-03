use crate::geometry::Rect;
use crate::window::WindowLimits;

/// Which code path started a layout pass — fact data a strategy may key on,
/// never an animation permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassOrigin {
    /// A command entry: insert, ratio, Slot Profile.
    Command,
    /// A keyboard swap or container swap (alt+shift+h/j/k/l and friends):
    /// the ADR-0044 tracer entry. Its yielding windows fly their stand-ins
    /// with one AppKit-native animation (the park path); every other entry
    /// routes through the same dual path (ADR-0044 §1).
    Swap,
    /// A reconcile pass the user asked for explicitly (Manual Reconcile):
    /// its corrections are layout changes like any command's, so the settled
    /// strategy animates the changed visible-Space windows (spec Q5).
    Reconcile,
    /// A display topology change reflowing the surviving displays' visible
    /// Spaces. Parked rescues and restore placements stay instant: they are
    /// first/last-state placements with no moving cover.
    DisplayReflow,
    /// A tile left the layout — the window was closed, minimized or hidden
    /// (per-window `WindowVanished`/`WindowMinimized`, or the App-level
    /// `ApplicationHidden`/`ApplicationTerminated`) and the pass reflows the
    /// survivors into the freed space. Only the survivors animate: the
    /// leaving window's own convergence (cover dismissal, unbind) is exactly
    /// the pre-animation path.
    WindowGone,
    /// The Split Handle MouseUp commit (ADR-0044 §6): the gesture updated
    /// only ratios, the handle overlay and the Focus Backdrop while live, so
    /// the release pass is the first layout write of the whole episode and
    /// takes the ADR-0044 §1 dual path — yielding windows park-fly, fitting
    /// windows direct-write with the system tween.
    SplitHandleRelease,
    /// Every other caller: startup adoption, event-driven reconcile (moves,
    /// resizes, activations — the event-storm noise the spec's instant
    /// semantics guard), rule moves, space-switch tails, layer toggles.
    Background,
}

impl PassOrigin {
    /// Whether a settled pass from this origin may begin a new layout
    /// animation. A running animation is still held or redirected whatever
    /// the origin; this only decides whether a window with no animation yet
    /// starts one. Event-driven move/resize reconcile writes instantly
    /// (spec entry matrix: an event storm must never produce animation
    /// noise); the command entries, Manual Reconcile, display reflow, the
    /// removal reflows (window closed/minimized/hidden, item #131) and the
    /// Split Handle release commit (ADR-0044 §6) join.
    pub const fn begins_layout_animation(self) -> bool {
        matches!(
            self,
            Self::Command
                | Self::Swap
                | Self::Reconcile
                | Self::DisplayReflow
                | Self::WindowGone
                | Self::SplitHandleRelease
        )
    }
}

/// The per-pass facts a presentation decision may consult and the park path
/// shares.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PassFacts {
    pub origin: PassOrigin,
    /// The visible frame this pass lays out into: the on-screen test's
    /// bounds.
    pub screen_bounds: Rect,
    /// Where parked windows wait offscreen.
    pub offscreen_corner: crate::OffscreenCorner,
}

/// Where an animation would start from (ADR-0044 §1's two rows).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationStart {
    /// The real window is on screen at the effect's `from` frame.
    RealWindow,
    /// The real window is parked and a stand-in already carries the motion;
    /// the flight retargets from wherever the stand-in is now.
    StandInFlight,
}

/// Which of the ADR-0044 §1 four branches one changed window takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationRoute {
    /// Real start, accommodated: one ordinary write; the system tweens it
    /// (the direct-write path).
    DirectWrite,
    /// Real start, not accommodated: stand-in covers first, the real window
    /// parks, the stand-in carries the motion and lands at the endpoint.
    ParkPath,
    /// Stand-in start, not accommodated: the stand-in flies to the target
    /// and stays stand-in — no identity switch while the target cannot hold
    /// the window's known limits.
    StandInFlight,
    /// Stand-in start, accommodated: the stand-in flies and the endpoint
    /// switches identity (the two-phase landing) once the size matches.
    StandInFlightWithLanding,
}

/// Route one changed window through the ADR-0044 §1 four branches. Pure:
/// `limits` is the window's own size-limit fact — the accommodation
/// predicate consults nothing else, not even who occupies the target.
pub fn animation_route(
    start: AnimationStart,
    target: Rect,
    limits: WindowLimits,
) -> AnimationRoute {
    let accommodated = crate::layout::accommodates(limits, target);
    match (start, accommodated) {
        (AnimationStart::RealWindow, true) => AnimationRoute::DirectWrite,
        (AnimationStart::RealWindow, false) => AnimationRoute::ParkPath,
        (AnimationStart::StandInFlight, false) => AnimationRoute::StandInFlight,
        (AnimationStart::StandInFlight, true) => AnimationRoute::StandInFlightWithLanding,
    }
}
