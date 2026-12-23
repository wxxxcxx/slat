use crate::snapshot_worker::{ResizeCompletion, SnapshotWorkerEvent, ThreadedSnapshotWorker};
use spool_domain::{
    Capture, DiagnosticsReporting, SnapshotTarget, WindowId, WindowReading, WindowScreenshot,
};

pub(crate) trait SnapshotRuntime {
    fn start(&mut self);
    fn stop(&mut self);
    fn register(&self, window_id: WindowId, generation: u64, target: SnapshotTarget);
    fn unregister(&self, window_id: WindowId);
    fn resize_completed(&self, window_id: WindowId, generation: u64, completion: ResizeCompletion);
    fn drain_events(&self) -> Vec<SnapshotWorkerEvent>;

    /// Synchronously capture a fresh decoded frame for `window_id` on the
    /// worker thread before covering and parking the real window.
    fn capture_immediate(&self, _window_id: WindowId) -> Option<WindowScreenshot> {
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

    fn capture_immediate(&self, window_id: WindowId) -> Option<WindowScreenshot> {
        ThreadedSnapshotWorker::capture_immediate(self, window_id)
    }
}
