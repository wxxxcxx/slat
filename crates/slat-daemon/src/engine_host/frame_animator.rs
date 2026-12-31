//! Stand-in flight timeline driver on `EngineHost`.
//!
//! All flight state and deadline tracking live in `self.presentation`
//! (`slat_platform_api::legacy::NativeAnim`). Takeoff hands one `NSAnimationContext` tween
//! to AppKit and the engine lands the exact target when the deadline elapses
//! (ADR-0047 Amendment).

mod advance;
mod interrupt;
mod stand_in;

use super::*;
use slat_platform_api::legacy::{
    DiagnosticEvent, DiagnosticLevel, LogicalWindowId, SpaceId, frame_write_axes,
};
use std::collections::BTreeSet;
use std::time::Instant;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Whether a stand-in flight timeline currently owns `window_id`. The
    /// Split Handle drag takes an in-flight window over from its current
    /// stand-in frame without landing the real window.
    pub(in crate::engine_host) fn has_active_stand_in_flights(&self) -> bool {
        !self.presentation.active_stand_in_flights().is_empty()
    }

    /// Earliest active stand-in flight endpoint on the legacy presentation
    /// timeline. The single tick scheduler wakes at this deadline.
    pub(in crate::engine_host) fn frame_animation_deadline(&self) -> Option<Instant> {
        let duration = self.frame_animation_spec.duration;
        self.presentation
            .active_stand_in_flights()
            .into_iter()
            .filter_map(|window| {
                self.presentation
                    .flight_state(window)
                    .and_then(|flight| flight.start)
            })
            .map(|start| start + duration)
            .min()
    }

    pub(in crate::engine_host) fn has_stand_in_frame_animation(
        &self,
        window_id: LogicalWindowId,
    ) -> bool {
        self.presentation.has_active_stand_in_flight(window_id)
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn active_stand_in_flight_windows(&self) -> BTreeSet<WindowId> {
        self.presentation
            .active_stand_in_flights()
            .into_iter()
            .filter_map(|id| u32::try_from(id.0).ok().map(WindowId))
            .collect()
    }

    pub(in crate::engine_host) fn has_frame_animation_for(&self, window_id: WindowId) -> bool {
        self.presentation
            .has_active_stand_in_flight(LogicalWindowId(u64::from(window_id.0)))
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn stand_in_frame_animation(
        &self,
        window_id: LogicalWindowId,
    ) -> Option<slat_platform_api::legacy::FlightState> {
        self.presentation
            .flight_state(window_id)
            .filter(|flight| flight.start.is_some())
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn frame_animation(
        &self,
        window_id: WindowId,
    ) -> Option<slat_platform_api::legacy::FlightState> {
        self.stand_in_frame_animation(LogicalWindowId(u64::from(window_id.0)))
    }
}
