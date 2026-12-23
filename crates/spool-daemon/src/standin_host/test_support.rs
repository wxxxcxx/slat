//! `#[cfg(test)]` builder and inspection hooks on `StandInHost`.

use super::host::{StandInHost, StandInHostPorts};
use super::parking_lease::ParkingSuppressionOwner;
use super::runtime::SnapshotRuntime;
use crate::snapshot_worker::{ResizeCompletion, SnapshotWorkerEvent};
use spool_domain::{
    DiagnosticsReporting, DisplayAndSpaceReading, LogicalWindowId, SnapshotTarget, SpaceId,
    StandInContent, StandInPresenter, WindowId, WindowReading, WindowScreenshot, WindowWriteError,
    WindowWriting, WriteIntent,
};
use std::collections::BTreeSet;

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
    pub(crate) fn for_test(presenter: impl StandInPresenter + 'static) -> Self {
        let mut host = Self::new(
            StandInHostPorts {
                presenter: Box::new(presenter),
                snapshots: Box::new(NoopSnapshots),
                writer: Box::new(NoopWriter),
                window_reading: Box::new(spool_testkit::ScriptedDesktop::default()),
                display_reading: Box::new(spool_testkit::ScriptedDesktop::default()),
                diagnostics: Box::new(spool_testkit::RecordingDiagnostics::new(
                    spool_domain::DiagnosticCategory::StandinSpace,
                )),
            },
            0,
        );
        host.default_test_ports = true;
        host
    }

    pub(crate) fn wire_default_test_ports(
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

    pub(crate) fn with_snapshots(mut self, snapshots: impl SnapshotRuntime + 'static) -> Self {
        self.snapshots.replace_runtime(Box::new(snapshots));
        self
    }

    pub(crate) fn with_writer(mut self, writer: impl WindowWriting + 'static) -> Self {
        self.writer = Box::new(writer);
        self.default_test_ports = false;
        self
    }

    pub(crate) fn with_window_reading(mut self, reader: impl WindowReading + 'static) -> Self {
        self.window_reading = Box::new(reader);
        self.default_test_ports = false;
        self
    }

    pub(crate) fn with_display_reading(
        mut self,
        reader: impl DisplayAndSpaceReading + 'static,
    ) -> Self {
        self.display_reading = Box::new(reader);
        self.default_test_ports = false;
        self
    }

    pub(crate) fn with_diagnostics(
        mut self,
        diagnostics: impl DiagnosticsReporting + 'static,
    ) -> Self {
        self.diagnostics = Box::new(diagnostics);
        self.default_test_ports = false;
        self
    }

    pub(crate) fn parking_suppressed(
        &self,
        owner: ParkingSuppressionOwner,
    ) -> BTreeSet<LogicalWindowId> {
        self.parking_leases.suppressed_for(owner)
    }

    pub(crate) fn pending_rebuild_target(&self, logical: LogicalWindowId) -> Option<SpaceId> {
        self.space_reconciler
            .pending
            .get(&logical)
            .map(|entry| entry.target_space)
    }

    pub(crate) fn surface_binding(&self, logical: LogicalWindowId) -> Option<WindowId> {
        self.surface_by_logical.get(&logical).copied()
    }

    pub(crate) fn seed_screenshot(
        &mut self,
        logical: LogicalWindowId,
        screenshot: WindowScreenshot,
    ) {
        self.snapshots.cache_screenshot(logical, screenshot);
    }

    pub(crate) fn cached_screenshot(&self, logical: LogicalWindowId) -> Option<&WindowScreenshot> {
        self.snapshots.cached_screenshot(logical)
    }

    pub(in crate::standin_host) fn presented_content(
        &self,
        logical: LogicalWindowId,
    ) -> Option<StandInContent> {
        self.presented_rects
            .contains_key(&logical)
            .then(|| StandInContent::Snapshot(self.snapshots.cached_screenshot(logical).cloned()))
    }

    pub(crate) fn snapshot_target(&self, logical: LogicalWindowId) -> Option<SnapshotTarget> {
        self.snapshots.target_for(logical)
    }

    pub(crate) fn deferred_snapshot_targets(&self) -> Vec<(LogicalWindowId, SnapshotTarget)> {
        self.snapshots.deferred_targets()
    }

    pub(crate) fn visible_windows(&self) -> &BTreeSet<LogicalWindowId> {
        self.snapshots.visible_windows()
    }

    pub(in crate::standin_host) fn forget_visible_window_for_test(
        &mut self,
        window_id: LogicalWindowId,
    ) {
        self.snapshots.forget_visible_for_test(window_id);
    }

    pub(in crate::standin_host) fn generation_for(
        &self,
        window_id: LogicalWindowId,
    ) -> Option<u64> {
        self.snapshots.generation_for(window_id)
    }
}
