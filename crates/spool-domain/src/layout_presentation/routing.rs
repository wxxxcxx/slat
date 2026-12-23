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
    /// only ratios and the handle overlay while live, so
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

/// Whether the Space being laid out is currently visible on a display.
///
/// Visible and hidden Spaces share the exact same reconcile and layout
/// pipeline; this flag is the single gate that decides whether target changes
/// fly a stand-in animation (`Visible`) or write the terminal state directly
/// (`Hidden`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceVisibility {
    Visible,
    Hidden,
}

/// Whether one changed window's target slot actually changed or only drifted
/// from an unchanged target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutChangeKind {
    /// The window's target slot or presentation effect changed (including
    /// initial placement). On a visible Space with an on-screen origin, this
    /// routes through a stand-in flight.
    TargetChanged,
    /// The target slot did not change; the live window drifted or missed its
    /// settled frame (`GeometryMismatch` / `TweenSettleCheck`). Writes
    /// directly with system EUI preserved instead of creating a stand-in.
    DriftCorrection,
}

/// The per-pass facts a presentation decision may consult and the park path
/// shares.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PassFacts {
    pub origin: PassOrigin,
    /// Whether the Space being laid out is visible to the user.
    pub space_visibility: SpaceVisibility,
    /// The visible frame this pass lays out into: the on-screen test's
    /// bounds.
    pub screen_bounds: Rect,
    /// Where parked windows wait offscreen.
    pub offscreen_corner: crate::OffscreenCorner,
    /// Configured stand-in fade-out duration for visible restores.
    pub standin_fade_out_duration_ms: u32,
}

/// Which of the ADR-0044 §1 accommodation branches one changed window takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationRoute {
    /// The target cannot hold the window's known limits: the stand-in flies to
    /// the target and stays stand-in — no identity switch while the target
    /// cannot hold the window.
    StandInFlight,
    /// The target fits: the stand-in flies and the endpoint switches identity
    /// (the two-phase landing) once the size matches.
    StandInFlightWithLanding,
}

/// Route one changed window by the ADR-0044 §1 accommodation predicate. Pure:
/// `limits` is the window's own size-limit fact — the predicate consults
/// nothing else, not even who occupies the target.
pub fn animation_route(target: Rect, limits: WindowLimits) -> AnimationRoute {
    let accommodated = crate::layout::accommodates(limits, target);
    if accommodated {
        AnimationRoute::StandInFlightWithLanding
    } else {
        AnimationRoute::StandInFlight
    }
}
