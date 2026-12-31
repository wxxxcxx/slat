//! Background snapshot sizing and capture.

mod refresh;
#[cfg(test)]
mod tests;
mod types;
mod worker;

#[cfg(test)]
use refresh::{finish_resize, refresh_target};
#[cfg(test)]
use types::RefreshTarget;
#[cfg(test)]
pub(crate) use types::{ResizeCompletion, SnapshotWorkerEvent};
pub use worker::ThreadedSnapshotWorker;

use slat_platform_api::legacy::WindowId;
use slat_platform_api::{
    ResizeCompletion as ApiResizeCompletion, SnapshotRuntime, SnapshotTarget,
    SnapshotWorkerEvent as ApiEvent,
};
use std::time::Instant;

impl<D, C, G> SnapshotRuntime for ThreadedSnapshotWorker<D, C, G>
where
    D: slat_platform_api::legacy::WindowReading + Clone + Send + 'static,
    C: slat_platform_api::legacy::Capture + Clone + Send + 'static,
    G: slat_platform_api::legacy::DiagnosticsReporting + Clone + Send + 'static,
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
    fn resize_completed(
        &self,
        window_id: WindowId,
        generation: u64,
        completion: ApiResizeCompletion,
    ) {
        ThreadedSnapshotWorker::resize_completed(self, window_id, generation, completion);
    }
    fn drain_events(&self) -> Vec<ApiEvent> {
        ThreadedSnapshotWorker::drain_events(self)
    }
    fn refresh_if_due(&self, now: Instant) {
        ThreadedSnapshotWorker::refresh_if_due(self, now);
    }
    fn next_deadline(&self, now: Instant) -> Option<Instant> {
        ThreadedSnapshotWorker::next_deadline(self, now)
    }
}
