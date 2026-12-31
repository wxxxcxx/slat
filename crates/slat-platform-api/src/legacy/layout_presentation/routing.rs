use crate::legacy::Rect;
use crate::legacy::window::WindowLimits;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassOrigin {
    Command,
    Swap,
    Reconcile,
    DisplayReflow,
    WindowGone,
    Background,
}

impl PassOrigin {
    pub const fn begins_layout_animation(self) -> bool {
        matches!(
            self,
            Self::Command | Self::Swap | Self::Reconcile | Self::DisplayReflow | Self::WindowGone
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
    pub offscreen_corner: crate::legacy::OffscreenCorner,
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
    let accommodated = crate::legacy::layout::accommodates(limits, target);
    if accommodated {
        AnimationRoute::StandInFlightWithLanding
    } else {
        AnimationRoute::StandInFlight
    }
}
