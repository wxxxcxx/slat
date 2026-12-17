use super::{EngineHost, GracefulRestoreRunner, restore_settle_delay};
use crate::identity_bridge::{logical_vec, surface_vec};
use spool_domain::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, ReadError, RescueOutcome,
    RestoreService, WindowWriting,
};
use std::collections::BTreeMap;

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
        let queued_at = std::time::Instant::now();
        let failures = self.observer.start();
        let observed = self.observer.observed_application_count();
        for failure in &failures {
            self.report_observation_failure(failure);
        }
        // Startup registration is queued to the AX worker, so this records the
        // synchronous scope decision (foreground applications only, capped)
        // rather than per-application AX latency. Failures arrive later
        // through the same observation-failure diagnostic.
        let mut fields = BTreeMap::new();
        fields.insert("observed".into(), observed.to_string());
        fields.insert("failures".into(), failures.len().to_string());
        fields.insert(
            "queueMicros".into(),
            queued_at.elapsed().as_micros().to_string(),
        );
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            "window observation scope",
            fields,
            BTreeMap::new(),
        ));
        if self.facts.effective_tiling_enabled() {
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

    /// Orphan rescue that answers the enumeration failure. The engine's own
    /// pause does not block it: a pause stops layout writes, while a window
    /// stranded offscreen is exactly what rescue exists for. Only the
    /// desktop-I/O gate applies, and the engine's parked windows are skipped
    /// by the same layout-memory predicate as before.
    pub(crate) fn rescue_checked(&mut self) -> Result<RescueOutcome, ReadError> {
        if !self.desktop_io_enabled {
            return Ok(RescueOutcome::new(0, 0, 0, 0));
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
        .try_orphan_rescue(|window_id| self.spaces.parks_real_window(window_id))
    }

    pub(crate) fn rescue(&mut self) -> RescueOutcome {
        self.rescue_checked()
            .unwrap_or_else(|_| RescueOutcome::new(0, 0, 0, 0))
    }

    pub(crate) fn graceful_restore(&mut self) -> usize {
        if !self.desktop_io_enabled {
            return 0;
        }
        let managed = self.spaces.managed_window_ids();
        let parked = self.spaces.parked_window_ids();
        if let Some(runner) = self.restore_runner.as_ref() {
            return runner.restore(&surface_vec(&managed), &surface_vec(&parked));
        }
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

/// Installs the port-level parallel restore used by the production daemon.
///
/// Accessibility answers on the target application's main thread, so windows of
/// one application cannot overlap and windows of different applications can.
/// [`ParallelRestoreService`](spool_domain::ParallelRestoreService) encodes
/// that split. Callers must call this before `start()`; a host without it keeps
/// the sequential `RestoreService` (unit tests, probes).
impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop + Clone + Sync + 'static,
    W: WindowWriting + Clone + Sync + 'static,
    G: DiagnosticsReporting + Clone + Sync + 'static,
{
    pub(crate) fn enable_parallel_restore(&mut self) {
        self.restore_runner = Some(Box::new(ParallelRestoreRunner {
            desktop: self.desktop.clone(),
            writer: self.writer.clone(),
            diagnostics: self.desktop_diagnostics.clone(),
            attempts: spool_domain::RESTORE_ATTEMPTS,
            settle: restore_settle_delay(),
        }));
    }
}

struct ParallelRestoreRunner<D, W, G> {
    desktop: D,
    writer: W,
    diagnostics: G,
    attempts: usize,
    settle: std::time::Duration,
}

impl<D, W, G> GracefulRestoreRunner for ParallelRestoreRunner<D, W, G>
where
    D: super::EngineDesktop + Sync,
    W: WindowWriting + Sync,
    G: DiagnosticsReporting + Sync,
{
    fn restore(
        &self,
        managed: &[spool_domain::WindowId],
        parked: &[spool_domain::WindowId],
    ) -> usize {
        spool_domain::ParallelRestoreService::new(
            &self.desktop,
            &self.desktop,
            &self.writer,
            &self.diagnostics,
        )
        .with_policy(self.attempts, self.settle)
        .graceful_restore(&logical_vec(managed), &logical_vec(parked))
    }
}
