//! Recording and no-op platform fakes: the stand-in presenter recorder, snapshot
//! runtimes, and window writers.

use super::*;
use crate::test_support_ids::{legacy_logical_to_surface, legacy_surface_to_logical};
use spool_domain::LogicalWindowId;

/// The platform-side presenter recorder. It stands in for
/// `SystemStandInPresenter`, so a call recorded here is the last hop before
/// AppKit draws.
#[derive(Clone, Default)]
pub(crate) struct RecordingPlatformPresenter {
    pub(crate) visibility: Rc<RefCell<Vec<(WindowId, bool)>>>,
    pub(crate) presentations: Rc<RefCell<Vec<(WindowId, StandInControlsPresentation)>>>,
}

impl StandInPresenter for RecordingPlatformPresenter {
    fn present(&mut self, _stand_in: StandIn, _rect: DomainRect, _content: StandInContent) {}

    fn dismiss(&mut self, _stand_in: StandIn) {}

    fn stand_in_window_number(&self, stand_in: StandIn) -> Option<LogicalWindowId> {
        Some(legacy_surface_to_logical(standin_window_number(stand_in)))
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        self.visibility
            .borrow_mut()
            .push((legacy_logical_to_surface(stand_in), visible));
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        self.presentations
            .borrow_mut()
            .push((legacy_logical_to_surface(stand_in), controls));
    }
    fn animate_stand_in_frame(
        &mut self,
        _stand_in: StandIn,
        _target: Rect,
        _duration_ms: u64,
    ) -> bool {
        true
    }
}

pub(crate) struct NoopSnapshotRuntime;
impl SnapshotRuntime for NoopSnapshotRuntime {
    fn start(&mut self) {}
    fn stop(&mut self) {}
    fn register(&self, _window_id: WindowId, _generation: u64, _target: SnapshotTarget) {}
    fn unregister(&self, _window_id: WindowId) {}
    fn resize_completed(
        &self,
        _window_id: WindowId,
        _generation: u64,
        _completion: ResizeCompletion,
    ) {
    }
    fn drain_events(&self) -> Vec<SnapshotWorkerEvent> {
        Vec::new()
    }
}

/// Snapshot worker stand-in for the full control → grace → resize chain: tests
/// queue the events the real worker would emit and read back how the engine
/// loop answered them.
#[derive(Default)]
pub(crate) struct RecordingSnapshotRuntime {
    pub(crate) events: RefCell<Vec<SnapshotWorkerEvent>>,
    pub(crate) registrations: RefCell<Vec<(WindowId, u64)>>,
    pub(crate) completions: RefCell<Vec<(WindowId, u64, ResizeCompletion)>>,
}

impl RecordingSnapshotRuntime {
    pub(crate) fn last_generation(&self, window_id: WindowId) -> Option<u64> {
        self.registrations
            .borrow()
            .iter()
            .rev()
            .find_map(|(window, generation)| (*window == window_id).then_some(*generation))
    }

    pub(crate) fn queue_resize_request(
        &self,
        window_id: WindowId,
        generation: u64,
        frame: DomainRect,
    ) {
        self.events
            .borrow_mut()
            .push(SnapshotWorkerEvent::ResizeRequest {
                window_id,
                generation,
                frame,
            });
    }
}

impl SnapshotRuntime for Rc<RefCell<RecordingSnapshotRuntime>> {
    fn start(&mut self) {}
    fn stop(&mut self) {}
    fn register(&self, window_id: WindowId, generation: u64, _target: SnapshotTarget) {
        self.borrow()
            .registrations
            .borrow_mut()
            .push((window_id, generation));
    }
    fn unregister(&self, _window_id: WindowId) {}
    fn resize_completed(&self, window_id: WindowId, generation: u64, completion: ResizeCompletion) {
        self.borrow()
            .completions
            .borrow_mut()
            .push((window_id, generation, completion));
    }
    fn drain_events(&self) -> Vec<SnapshotWorkerEvent> {
        std::mem::take(&mut *self.borrow().events.borrow_mut())
    }
}

/// The writer `ManagedStandIns` uses to park a real window before capture. The
/// engine's own `TestWriter` sits behind a separate path, so anything recorded
/// here is exactly the resize the snapshot worker asked for.
#[derive(Clone, Default)]
pub(crate) struct RecordingParkWriter {
    pub(crate) parks: Rc<RefCell<Vec<(WindowId, DomainRect)>>>,
}

impl WindowWriting for RecordingParkWriter {
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        self.parks.borrow_mut().push((window_id, intent.frame));
        Ok(())
    }

    fn raise(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }

    fn activate(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }

    fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }
}

pub(crate) struct NoopWriter;
impl WindowWriting for NoopWriter {
    fn write(&self, _window_id: WindowId, _intent: WriteIntent) -> Result<(), WindowWriteError> {
        Ok(())
    }

    fn raise(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }

    fn activate(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }

    fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }
}
