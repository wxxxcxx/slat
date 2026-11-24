use super::{EngineHost, restore_settle_delay};
use spool_domain::{DiagnosticsReporting, RescueOutcome, RestoreService, WindowWriting};

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn start(&mut self) {
        self.standins.start();
        self.start_stage_manager();
        if let Err(error) = self.events.start() {
            self.report_error("system event observation unavailable", error);
        }
        self.pointer.start();
        for failure in self.observer.start() {
            self.report_observation_failure(&failure);
        }
        if self.engine.effective_tiling_enabled() {
            let _ = self.rescue();
            self.retile_and_apply();
        }
    }

    fn start_stage_manager(&mut self) {
        if let Err(error) = self.stage_manager.start() {
            self.report_error("stage manager observation unavailable", error);
        }
        match self.stage_manager.read() {
            Ok(enabled) => self.on_stage_manager_observation(
                spool_domain::StageManagerObservation::Enabled(enabled),
            ),
            Err(reason) => self.on_stage_manager_observation(
                spool_domain::StageManagerObservation::Failed(reason),
            ),
        }
    }

    #[cfg(debug_assertions)]
    pub(crate) fn start_stage_manager_for_e2e(&mut self) {
        self.start_stage_manager();
    }

    pub(crate) fn rescue(&mut self) -> RescueOutcome {
        if !self.engine.effective_tiling_enabled() || !self.desktop_io_enabled {
            return RescueOutcome::new(0, 0, 0, 0);
        }
        // The restore service waits for a fresh snapshot per read and never
        // pins one across its writes: a pinned generation would answer the
        // readback with the frames from before the windows were moved.
        RestoreService::new(
            &self.desktop,
            &self.desktop,
            &self.writer,
            &self.desktop_diagnostics,
        )
        .with_policy(spool_domain::RESTORE_ATTEMPTS, restore_settle_delay())
        .orphan_rescue(|window_id| self.engine.parks_real_window(window_id))
    }

    pub(crate) fn graceful_restore(&mut self) -> usize {
        if !self.desktop_io_enabled {
            return 0;
        }
        let managed = self.engine.managed_window_ids();
        let parked = self.engine.parked_window_ids();
        // See `rescue`: restore owns the snapshot reads around its own writes.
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
