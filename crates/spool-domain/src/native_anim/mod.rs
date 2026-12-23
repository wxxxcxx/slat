//! AppKit-native stand-in animation state (ADR-0044 §3).
//!
//! `NativeAnim` keeps no clock and advances no per-frame timeline: the
//! platform layer interpolates the stand-in's frame with one AppKit animation
//! call, and the completion callback only registers a landing request. The
//! engine loop boundary drains that request serially (ADR-0014: no new
//! threads, timers, or run-loop sources).
//!
//! State per window is a [`FlightState`] with three phases:
//!
//! - [`FlightPhase::Queued`]: the flight is claimed but not yet handed to the
//!   platform; `pending_stand_in_flights` drains it.
//! - [`FlightPhase::Flying`]: the platform is animating; a completion moves
//!   the flight to [`FlightPhase::Completed`].
//! - [`FlightPhase::Completed`]: the stand-in sits at the target rect; the
//!   landing is emitted through `advance` when the flight intended one.

mod flights;
#[cfg(test)]
mod persistent_tests;
mod presentation;
#[cfg(test)]
mod tests;
mod types;

pub use flights::NativeAnim;
pub use types::{FlightIntent, FlightPhase, FlightState};
