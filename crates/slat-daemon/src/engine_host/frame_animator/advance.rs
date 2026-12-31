//! Deadline-driven landing of active stand-in flights.

use super::*;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    pub(in crate::engine_host) fn advance_frame_animations(&mut self, now: Instant) {
        if self.presentation.active_stand_in_flights().is_empty() {
            return;
        }
        if !self.facts.effective_tiling_enabled() || !self.desktop_io_enabled {
            self.cancel_frame_animations("layout writes are gated");
            return;
        }
        if self.slot_drag.is_some()
            || (self.split_handle_drag.is_active() && self.split_handle_follow.is_none())
        {
            self.settle_frame_animations_for_gesture("a gesture owns the frames");
            return;
        }
        let spec = self.frame_animation_spec;
        let due = self.presentation.due_stand_in_flights(&spec, now);
        let due_windows: BTreeSet<LogicalWindowId> =
            due.iter().map(|(window_id, _)| *window_id).collect();
        // Every non-expired flight writes its engine-interpolated frame and
        // opacity this tick; the implementation package only sets the frame.
        for window_id in self.presentation.active_stand_in_flights() {
            if due_windows.contains(&window_id) {
                continue;
            }
            let Some((frame, opacity)) =
                self.presentation.stand_in_sample_at(window_id, &spec, now)
            else {
                continue;
            };
            let last_written = self
                .presentation
                .flight_state(window_id)
                .map(|flight| flight.last_written);
            if last_written == Some(frame) {
                continue;
            }
            if !self.standins.set_stand_in_frame(window_id, frame) {
                self.degrade_stand_in_frame_animation(window_id, frame);
                continue;
            }
            if let Some(alpha) = opacity {
                self.standins.set_stand_in_opacity(window_id, alpha);
            }
            self.presentation
                .record_flight_landed_frame(window_id, frame);
        }
        for (window_id, target) in due {
            if !self.standins.set_stand_in_frame(window_id, target) {
                self.degrade_stand_in_frame_animation(window_id, target);
                continue;
            }
            if let Some(flight) = self.presentation.flight_state(window_id)
                && let Some((_, end_alpha)) = flight.opacity
            {
                self.standins.set_stand_in_opacity(window_id, end_alpha);
            }
            self.presentation
                .record_flight_landed_frame(window_id, target);
            self.finish_stand_in_frame_animation(window_id);
        }
    }
}
