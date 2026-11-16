use super::{EngineHost, restore_settle_delay};
use spool_domain::{
    DiagnosticsReporting, DisplayAndSpaceReading, PointerReading, RescueOutcome, RestoreService,
    WindowWriting,
};

impl<D, W, G> EngineHost<D, W, G>
where
    D: spool_domain::WindowReading + DisplayAndSpaceReading + PointerReading,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn start(&mut self) {
        self.standins.start();
        if let Err(error) = self.events.start() {
            self.report_error("system event observation unavailable", error);
        }
        self.pointer.start();
        for failure in self.observer.start() {
            self.report_observation_failure(&failure);
        }
        let _ = self.rescue();
        self.retile_and_apply();
    }

    pub(crate) fn rescue(&mut self) -> RescueOutcome {
        if !self.desktop_io_enabled {
            return RescueOutcome::new(0, 0, 0, 0);
        }
        RestoreService::new(
            &self.desktop,
            &self.desktop,
            &self.writer,
            &self.desktop_diagnostics,
        )
        .with_policy(spool_domain::RESTORE_ATTEMPTS, restore_settle_delay())
        .orphan_rescue(|window_id| {
            self.engine
                .model()
                .layout_memory
                .parks_real_window(window_id)
        })
    }

    pub(crate) fn graceful_restore(&mut self) -> usize {
        if !self.desktop_io_enabled {
            return 0;
        }
        let managed = self.engine.model().all_managed_window_ids();
        let parked = self.engine.model().layout_memory.parked_window_ids();
        RestoreService::new(
            &self.desktop,
            &self.desktop,
            &self.writer,
            &self.desktop_diagnostics,
        )
        .with_policy(spool_domain::RESTORE_ATTEMPTS, restore_settle_delay())
        .graceful_restore(&managed, &parked)
    }
}
