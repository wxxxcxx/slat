use super::registry_ports;
use super::{EngineHost, GracefulRestoreRunner, restore_settle_delay};
use slat_platform_api::legacy::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, LogicalWindowId, ReadError,
    RescueOutcome, RestoreService, WindowFilterOptions, WindowWriting,
};
use std::collections::BTreeMap;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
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
        // Startup advisory writes (orphan rescue, initial layout pass) are
        // captured as desired state; issue them before the first loop tick.
        self.converge_desired_geometry_at(std::time::Instant::now());
    }

    fn start_stage_manager(&mut self) {
        if let Err(error) = self.stage_manager.start() {
            self.report_error("stage manager observation unavailable", error);
        }
        match self.stage_manager.read() {
            Ok(enabled) => self.on_stage_manager_observation(
                slat_platform_api::legacy::StageManagerObservation::Enabled(enabled),
            ),
            Err(reason) => self.on_stage_manager_observation(
                slat_platform_api::legacy::StageManagerObservation::Failed(reason),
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
        self.register_inventory_windows();
        // The restore service waits for a fresh snapshot per read and never
        // pins one across its writes: a pinned generation would answer the
        // readback with the frames from before the windows were moved.
        let reader = registry_ports::RegistryReader::new(&self.desktop, &self.identity);
        let writer = super::writers::direct_registry_writer(&self.writer, &self.identity);
        RestoreService::new(&reader, &reader, &writer, &self.desktop_diagnostics)
            .with_policy(
                slat_platform_api::legacy::RESTORE_ATTEMPTS,
                restore_settle_delay(),
            )
            .try_orphan_rescue(|window_id| self.spaces.parks_real_window(window_id))
    }

    /// Register every window in the current inventory so the restore adapters
    /// can translate its surface ids to logical ids.
    fn register_inventory_windows(&mut self) {
        let Ok(windows) = self
            .desktop
            .windows(WindowFilterOptions::anywhere_any_window(), None)
        else {
            return;
        };
        for window in windows {
            self.resolve_surface(window.id, window.pid);
        }
    }

    pub(crate) fn rescue(&mut self) -> RescueOutcome {
        self.rescue_checked()
            .unwrap_or_else(|_| RescueOutcome::new(0, 0, 0, 0))
    }

    pub(crate) fn graceful_restore(&mut self) -> usize {
        if !self.desktop_io_enabled {
            return 0;
        }
        self.register_inventory_windows();
        let managed = self.spaces.managed_window_ids();
        let parked = self.spaces.parked_window_ids();
        if let Some(runner) = self.restore_runner.as_mut() {
            runner.bind_identity(self.identity.clone());
            return runner.restore(&managed, &parked);
        }
        // See `rescue`: restore owns the snapshot reads around its own writes.
        let reader = registry_ports::RegistryReader::new(&self.desktop, &self.identity);
        let writer = super::writers::direct_registry_writer(&self.writer, &self.identity);
        RestoreService::new(&reader, &reader, &writer, &self.desktop_diagnostics)
            .with_policy(
                slat_platform_api::legacy::RESTORE_ATTEMPTS,
                restore_settle_delay(),
            )
            .graceful_restore(&managed, &parked)
    }
}

/// Installs the port-level parallel restore used by the production daemon.
///
/// Accessibility answers on the target application's main thread, so windows of
/// one application cannot overlap and windows of different applications can.
/// [`ParallelRestoreService`](slat_platform_api::legacy::ParallelRestoreService) encodes
/// that split. Callers must call this before `start()`; a host without it keeps
/// the sequential `RestoreService` (unit tests, probes).
impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop + Clone + Sync + 'static,
    W: WindowWriting + Clone + Sync + 'static,
    G: DiagnosticsReporting + Clone + Sync + 'static,
    S: crate::standin_host::StandInHostPort,
{
    pub(crate) fn enable_parallel_restore(&mut self) {
        self.restore_runner = Some(Box::new(ParallelRestoreRunner {
            desktop: self.desktop.clone(),
            writer: self.writer.clone(),
            diagnostics: self.desktop_diagnostics.clone(),
            attempts: slat_platform_api::legacy::RESTORE_ATTEMPTS,
            settle: restore_settle_delay(),
            identity: None,
        }));
    }
}

struct ParallelRestoreRunner<D, W, G> {
    desktop: D,
    writer: W,
    diagnostics: G,
    attempts: usize,
    settle: std::time::Duration,
    identity: Option<crate::identity::WindowIdentityRegistry>,
}

impl<D, W, G> GracefulRestoreRunner for ParallelRestoreRunner<D, W, G>
where
    D: super::EngineDesktop + Sync,
    W: WindowWriting + Sync,
    G: DiagnosticsReporting + Sync,
{
    fn bind_identity(&mut self, identity: crate::identity::WindowIdentityRegistry) {
        self.identity = Some(identity);
    }

    fn restore(&self, managed: &[LogicalWindowId], parked: &[LogicalWindowId]) -> usize {
        let Some(identity) = self.identity.as_ref() else {
            self.diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Error,
                "parallel restore has no identity binding",
                BTreeMap::new(),
                BTreeMap::new(),
            ));
            return managed.len() + parked.len();
        };
        let reader = registry_ports::RegistryReader::new(&self.desktop, identity);
        let writer = super::writers::direct_registry_writer(&self.writer, identity);
        slat_platform_api::legacy::ParallelRestoreService::new(
            &reader,
            &reader,
            &writer,
            &self.diagnostics,
        )
        .with_policy(self.attempts, self.settle)
        .graceful_restore(managed, parked)
    }
}
