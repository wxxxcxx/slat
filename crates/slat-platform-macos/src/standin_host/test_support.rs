//! `#[cfg(test)]` builder and inspection hooks on `StandInHost`.

use super::host::{StandInHost, StandInHostPorts};
use super::parking_lease::ParkingSuppressionOwner;
use crate::legacy::{
    DiagnosticsReporting, DisplayAndSpaceReading, LogicalWindowId, SnapshotTarget, SpaceId,
    StandInContent, StandInPresenter, WindowId, WindowReading, WindowScreenshot, WindowWriteError,
    WindowWriting, WriteIntent,
};
use slat_platform_api::{ResizeCompletion, SnapshotRuntime, SnapshotWorkerEvent};
use std::collections::BTreeSet;

struct NoopDesktop;

impl WindowReading for NoopDesktop {
    fn windows(
        &self,
        _filter: crate::legacy::WindowFilterOptions,
        _display: Option<&crate::legacy::DisplayId>,
    ) -> Result<Vec<crate::legacy::Window>, crate::legacy::ReadError> {
        Ok(Vec::new())
    }
    fn live_window(
        &self,
        _window_id: WindowId,
    ) -> Result<Option<crate::legacy::LiveWindow>, crate::legacy::ReadError> {
        Ok(None)
    }
    fn size_limits(
        &self,
        _window_id: WindowId,
    ) -> Result<crate::legacy::WindowLimits, crate::legacy::ReadError> {
        Err(crate::legacy::ReadError::Unavailable(
            "no test desktop".into(),
        ))
    }
    fn focused_window(
        &self,
    ) -> Result<Option<crate::legacy::LiveWindow>, crate::legacy::ReadError> {
        Ok(None)
    }
    fn window_ids_at(
        &self,
        _point: crate::legacy::Point,
    ) -> Result<Vec<WindowId>, crate::legacy::ReadError> {
        Ok(Vec::new())
    }
}

impl DisplayAndSpaceReading for NoopDesktop {
    fn displays(&self) -> Result<Vec<crate::legacy::DisplayInfo>, crate::legacy::ReadError> {
        Ok(Vec::new())
    }
    fn spaces(
        &self,
        _display: &crate::legacy::DisplayId,
    ) -> Result<Option<Vec<crate::legacy::SpaceId>>, crate::legacy::ReadError> {
        Ok(None)
    }
    fn current_space(
        &self,
        _display: &crate::legacy::DisplayId,
    ) -> Result<Option<crate::legacy::SpaceId>, crate::legacy::ReadError> {
        Ok(None)
    }
    fn menu_bar_height(
        &self,
        _display: &crate::legacy::DisplayId,
    ) -> Result<Option<f64>, crate::legacy::ReadError> {
        Ok(None)
    }
    fn active_space(&self) -> Result<Option<crate::legacy::SpaceId>, crate::legacy::ReadError> {
        Ok(None)
    }
    fn spaces_of_window(
        &self,
        _window_id: WindowId,
    ) -> Result<Option<Vec<crate::legacy::SpaceId>>, crate::legacy::ReadError> {
        Ok(None)
    }
}

struct NoopDiagnostics;

impl DiagnosticsReporting for NoopDiagnostics {
    fn category(&self) -> crate::legacy::DiagnosticCategory {
        crate::legacy::DiagnosticCategory::StandinSpace
    }
    fn is_enabled(&self, _level: crate::legacy::DiagnosticLevel) -> bool {
        false
    }
    fn report(&self, _event: crate::legacy::DiagnosticEvent) {}
}

struct NoopSnapshots;
impl SnapshotRuntime for NoopSnapshots {
    fn start(&mut self) {}
    fn stop(&mut self) {}
    fn register(&self, _: WindowId, _: u64, _: SnapshotTarget) {}
    fn unregister(&self, _: WindowId) {}
    fn resize_completed(&self, _: WindowId, _: u64, _: ResizeCompletion) {}
    fn drain_events(&self) -> Vec<SnapshotWorkerEvent> {
        Vec::new()
    }
}

struct NoopWriter;
impl WindowWriting for NoopWriter {
    fn write(&self, _: WindowId, _: WriteIntent) -> Result<(), WindowWriteError> {
        Ok(())
    }
    fn raise(&self, _: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }
    fn activate(&self, _: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }
    fn minimize(&self, _: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }
}

impl StandInHost {
    pub fn for_test(presenter: impl StandInPresenter + 'static) -> Self {
        let mut host = Self::new(
            StandInHostPorts {
                presenter: Box::new(presenter),
                snapshots: Box::new(NoopSnapshots),
                writer: Box::new(NoopWriter),
                window_reading: Box::new(NoopDesktop),
                display_reading: Box::new(NoopDesktop),
                diagnostics: Box::new(NoopDiagnostics),
            },
            0,
        );
        host.default_test_ports = true;
        host
    }

    pub fn wire_observation_ports(
        &mut self,
        window_reading: impl WindowReading + 'static,
        display_reading: impl DisplayAndSpaceReading + 'static,
    ) {
        self.window_reading = Box::new(window_reading);
        self.display_reading = Box::new(display_reading);
    }

    pub fn wire_default_test_ports(
        mut self,
        writer: impl WindowWriting + 'static,
        window_reading: impl WindowReading + 'static,
        display_reading: impl DisplayAndSpaceReading + 'static,
        diagnostics: impl DiagnosticsReporting + 'static,
    ) -> Self {
        if self.default_test_ports {
            self.writer = Box::new(writer);
            self.window_reading = Box::new(window_reading);
            self.display_reading = Box::new(display_reading);
            self.diagnostics = Box::new(diagnostics);
            self.default_test_ports = false;
        }
        self
    }

    pub fn with_snapshots(mut self, snapshots: impl SnapshotRuntime + 'static) -> Self {
        self.snapshots.replace_runtime(Box::new(snapshots));
        self
    }

    pub fn with_writer(mut self, writer: impl WindowWriting + 'static) -> Self {
        self.writer = Box::new(writer);
        self.default_test_ports = false;
        self
    }

    pub fn with_window_reading(mut self, reader: impl WindowReading + 'static) -> Self {
        self.window_reading = Box::new(reader);
        self.default_test_ports = false;
        self
    }

    pub fn with_display_reading(mut self, reader: impl DisplayAndSpaceReading + 'static) -> Self {
        self.display_reading = Box::new(reader);
        self.default_test_ports = false;
        self
    }

    pub fn with_diagnostics(mut self, diagnostics: impl DiagnosticsReporting + 'static) -> Self {
        self.diagnostics = Box::new(diagnostics);
        self.default_test_ports = false;
        self
    }

    pub fn parking_suppressed(&self, owner: ParkingSuppressionOwner) -> BTreeSet<LogicalWindowId> {
        self.parking_leases.suppressed_for(owner)
    }

    pub fn pending_rebuild_target(&self, logical: LogicalWindowId) -> Option<SpaceId> {
        self.space_reconciler
            .pending
            .get(&logical)
            .map(|entry| entry.target_space)
    }

    pub fn surface_binding(&self, logical: LogicalWindowId) -> Option<WindowId> {
        self.surface_by_logical.get(&logical).copied()
    }

    pub fn seed_screenshot(&mut self, logical: LogicalWindowId, screenshot: WindowScreenshot) {
        self.snapshots.cache_screenshot(logical, screenshot);
    }

    pub fn cached_screenshot(&self, logical: LogicalWindowId) -> Option<&WindowScreenshot> {
        self.snapshots.cached_screenshot(logical)
    }

    pub fn presented_content(&self, logical: LogicalWindowId) -> Option<StandInContent> {
        self.presented_rects
            .contains_key(&logical)
            .then(|| StandInContent::Snapshot(self.snapshots.cached_screenshot(logical).cloned()))
    }

    pub fn snapshot_target(&self, logical: LogicalWindowId) -> Option<SnapshotTarget> {
        self.snapshots.target_for(logical)
    }

    pub fn deferred_snapshot_targets(&self) -> Vec<(LogicalWindowId, SnapshotTarget)> {
        self.snapshots.deferred_targets()
    }

    pub fn visible_windows(&self) -> &BTreeSet<LogicalWindowId> {
        self.snapshots.visible_windows()
    }

    pub fn forget_visible_window_for_test(&mut self, window_id: LogicalWindowId) {
        self.snapshots.forget_visible_for_test(window_id);
    }

    pub fn generation_for(&self, window_id: LogicalWindowId) -> Option<u64> {
        self.snapshots.generation_for(window_id)
    }
}
