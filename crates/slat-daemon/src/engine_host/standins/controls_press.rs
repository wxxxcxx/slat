//! Engine-side control input delegation to the implementation-package host.

use super::*;
use slat_platform_api::legacy::Point;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    pub(in crate::engine_host) fn begin_standin_control_press(&mut self, point: Point) -> bool {
        self.standins.begin_control_press(point, self.focus_event())
    }

    pub(in crate::engine_host) fn update_standin_control_drag(&mut self, point: Point) -> bool {
        self.standins.update_control_drag(point, self.focus_event())
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn finish_standin_control_press(&mut self, point: Point) -> bool {
        self.finish_standin_control_press_at(point, Instant::now())
    }

    pub(in crate::engine_host) fn finish_standin_control_press_at(
        &mut self,
        point: Point,
        now: Instant,
    ) -> bool {
        let was_active = self.standins.controls_pressed();
        let _ = self
            .standins
            .finish_control_press(point, self.focus_event());
        for (window, action) in self.standins.take_control_actions() {
            self.dispatch_standin_control(window, action.control(), now);
        }
        was_active
    }
}
