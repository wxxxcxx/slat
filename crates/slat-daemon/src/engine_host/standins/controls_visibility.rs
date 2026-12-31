//! Engine-side visibility delegation to the implementation-package host.

use super::*;
use slat_domain::Point;
use slat_engine::DirtyReason;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    #[cfg(test)]
    pub(in crate::engine_host) fn controls_are_pending_for(&self, window: LogicalWindowId) -> bool {
        self.control_grace.contains(window)
    }

    pub(in crate::engine_host) fn update_standin_control_hover(&mut self, point: Point) {
        if self
            .standins
            .update_control_hover(point, self.focus_event())
        {
            self.scheduler
                .mark_dirty(DirtyReason::StandinCapabilityPending);
        }
    }

    pub(super) fn clear_standin_control_hover(&mut self) {
        self.standins.clear_control_hover(self.focus_event());
    }

    pub(in crate::engine_host) fn present_standin_controls(&mut self, window: LogicalWindowId) {
        self.standins
            .present_controls_cluster(window, self.focus_event());
    }

    pub(in crate::engine_host) fn refresh_standin_control_visibility(&mut self) {
        self.standins
            .refresh_controls_visibility(self.focus_event());
    }

    pub(in crate::engine_host) fn hide_standin_controls(&mut self) {
        self.standins.hide_controls();
    }

    pub(in crate::engine_host) fn clear_standin_controls(&mut self) {
        self.standins.clear_controls();
    }

    pub(in crate::engine_host) fn reset_standin_controls(&mut self) {
        self.standins.reset_controls();
    }
}
