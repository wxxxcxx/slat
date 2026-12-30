use crate::snapshot_worker::{ResizeCompletion, SnapshotWorkerEvent, ThreadedSnapshotWorker};
use slat_domain::{Capture, DiagnosticsReporting, SnapshotTarget, WindowId, WindowReading};
use std::time::Instant;

pub(crate) trait SnapshotRuntime {
    fn start(&mut self);
    fn stop(&mut self);
    fn register(&self, window_id: WindowId, generation: u64, target: SnapshotTarget);
    fn unregister(&self, window_id: WindowId);
    fn resize_completed(&self, window_id: WindowId, generation: u64, completion: ResizeCompletion);
    fn drain_events(&self) -> Vec<SnapshotWorkerEvent>;
    /// Tick-driven periodic refresh request. The worker thread only performs
    /// the blocking capture; the main tick owns the cadence.
    fn refresh_if_due(&self, _now: Instant) {}
    fn next_deadline(&self, _now: Instant) -> Option<Instant> {
        None
    }
}

impl<D, C, G> SnapshotRuntime for ThreadedSnapshotWorker<D, C, G>
where
    D: WindowReading + Clone + Send + 'static,
    C: Capture + Clone + Send + 'static,
    G: DiagnosticsReporting + Clone + Send + 'static,
{
    fn start(&mut self) {
        ThreadedSnapshotWorker::start(self);
    }

    fn stop(&mut self) {
        ThreadedSnapshotWorker::stop(self);
    }

    fn register(&self, window_id: WindowId, generation: u64, target: SnapshotTarget) {
        ThreadedSnapshotWorker::register(self, window_id, generation, target);
    }

    fn unregister(&self, window_id: WindowId) {
        ThreadedSnapshotWorker::unregister(self, window_id);
    }

    fn resize_completed(&self, window_id: WindowId, generation: u64, completion: ResizeCompletion) {
        ThreadedSnapshotWorker::resize_completed(self, window_id, generation, completion);
    }

    fn drain_events(&self) -> Vec<SnapshotWorkerEvent> {
        ThreadedSnapshotWorker::drain_events(self)
    }

    fn refresh_if_due(&self, now: Instant) {
        ThreadedSnapshotWorker::refresh_if_due(self, now);
    }

    fn next_deadline(&self, now: Instant) -> Option<Instant> {
        ThreadedSnapshotWorker::next_deadline(self, now)
    }
}
