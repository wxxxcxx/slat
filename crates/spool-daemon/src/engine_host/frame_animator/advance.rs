//! Deadline-driven landing of active stand-in flights.

use super::*;
use spool_domain::StandInPresenter;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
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
        for (window_id, target) in due {
            if !self.standins.set_stand_in_frame(window_id, target) {
                self.degrade_stand_in_frame_animation(window_id, target);
                continue;
            }
            self.presentation
                .record_flight_landed_frame(window_id, target);
            self.finish_stand_in_frame_animation(window_id);
        }
    }
}
