use crate::legacy::Rect;
use std::time::Instant;

/// What the park path will do with a flight's endpoint (ADR-0044 §3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlightIntent {
    /// Land the real window at the endpoint when the flight completes: the
    /// target container accommodated the window when the flight started.
    Land,
    /// A resident Snapshot Proxy's cover-only flight (ADR-0044 §3, 2026-12-04
    /// Amendment): the visible endpoint is the new proxy rect, while the real
    /// window stays at its offscreen park — there is no identity switch to
    /// land. Completions retire the flight; interruptions leave the real
    /// window parked (the two frames stay separate).
    Resident,
    /// A parked proxy releasing back to a real floating or un-tiled window
    /// (ToggleFloating Tiled→Floating, or Toggle tiling off): the stand-in
    /// animates to the real window's target size/rect, then unparks the real
    /// window directly beneath the stand-in and fades the stand-in out.
    ReleaseProxy,
    /// A sibling pushed off-screen when another window maximizes: the stand-in
    /// slides out past the screen edge alongside the expanding maximized
    /// window, then dismisses while the real window remains parked off-screen.
    DismissParked,
}

/// One window's native stand-in flight and its deadline timeline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlightState {
    /// The frame the episode started from: a later interruption restores it
    /// (ADR-0032: no rollback except on explicit cancel).
    pub origin: Rect,
    pub target: Rect,
    pub intent: FlightIntent,
    pub phase: FlightPhase,
    /// Optional `(start_alpha, end_alpha)` fade synchronized with the flight.
    pub opacity: Option<(f64, f64)>,
    /// When the current stand-in frame timeline segment started (`Some` while
    /// an active stand-in timeline is running).
    pub start: Option<Instant>,
    /// The frame the current segment interpolates from (retargets update this
    /// to the visible frame they started at).
    pub segment_from: Rect,
    /// Last frame written to the stand-in (fallback origin on retarget when
    /// the platform window frame is unreadable).
    pub last_written: Rect,
}

/// The three phases of a native flight (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlightPhase {
    Queued,
    Flying,
    Completed,
}
