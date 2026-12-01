use crate::Rect;

/// What the park path will do with a flight's endpoint (ADR-0044 §3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlightIntent {
    /// Land the real window at the endpoint when the flight completes: the
    /// target container accommodated the window when the flight started.
    Land,
    /// The flight only moves the stand-in (retarget, or the container could
    /// not accommodate the window): the next layout pass re-routes from live
    /// facts.
    Hover,
}

/// One window's native flight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlightState {
    /// The frame the episode started from: a later interruption restores it
    /// (ADR-0032: no rollback except on explicit cancel).
    pub origin: Rect,
    pub target: Rect,
    pub intent: FlightIntent,
    pub phase: FlightPhase,
}

/// The three phases of a native flight (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlightPhase {
    Queued,
    Flying,
    Completed,
}
