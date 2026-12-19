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

/// The platform-side presenter as a frame ledger: every `present` rect and
/// every per-frame write, in order. A snapshot worker `Ready` re-presents the
/// cover at the rect the wrapper believes it shows, so the last entry is the
/// frame a viewer would see.
#[derive(Clone, Default)]
pub(crate) struct FrameLedgerPresenter {
    pub(crate) frames: Rc<RefCell<Vec<(WindowId, StandInWriteKind, DomainRect)>>>,
    pub(crate) live_frames: Rc<RefCell<BTreeMap<WindowId, DomainRect>>>,
    /// Every opacity write, in order: `(window, alpha)`.
    pub(crate) opacities: Rc<RefCell<Vec<(WindowId, f64)>>>,
    /// The windows whose frame timeline the engine currently owns, and every
    /// flight it handed over: `(window, target, duration_ms)`.
    pub(crate) timelines: Rc<RefCell<BTreeSet<WindowId>>>,
    pub(crate) flights: Rc<RefCell<Vec<(WindowId, DomainRect, u64)>>>,
}

/// Which platform call moved a cover: a `present` or a frame write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StandInWriteKind {
    Present,
    Frame,
}

impl StandInPresenter for FrameLedgerPresenter {
    fn present(&mut self, stand_in: StandIn, rect: DomainRect, _content: StandInContent) {
        self.frames.borrow_mut().push((
            legacy_logical_to_surface(stand_in),
            StandInWriteKind::Present,
            rect,
        ));
        self.live_frames
            .borrow_mut()
            .insert(legacy_logical_to_surface(stand_in), rect);
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        self.live_frames
            .borrow_mut()
            .remove(&legacy_logical_to_surface(stand_in));
    }

    fn stand_in_window_number(&self, stand_in: StandIn) -> Option<LogicalWindowId> {
        Some(legacy_surface_to_logical(standin_window_number(stand_in)))
    }

    fn set_stand_in_frame(&mut self, stand_in: StandIn, rect: DomainRect) -> bool {
        let surface = legacy_logical_to_surface(stand_in);
        if !self.live_frames.borrow().contains_key(&surface) {
            return false;
        }
        self.frames
            .borrow_mut()
            .push((surface, StandInWriteKind::Frame, rect));
        self.live_frames.borrow_mut().insert(surface, rect);
        true
    }

    fn set_stand_in_opacity(&mut self, stand_in: StandIn, alpha: f64) {
        self.opacities
            .borrow_mut()
            .push((legacy_logical_to_surface(stand_in), alpha));
    }

    fn begin_stand_in_frame_timeline(&mut self, stand_in: StandIn, _target: DomainRect) {
        self.timelines
            .borrow_mut()
            .insert(legacy_logical_to_surface(stand_in));
    }

    fn end_stand_in_frame_timeline(&mut self, stand_in: StandIn) {
        self.timelines
            .borrow_mut()
            .remove(&legacy_logical_to_surface(stand_in));
    }

    fn animate_stand_in_frame(
        &mut self,
        stand_in: StandIn,
        target: DomainRect,
        duration_ms: u64,
    ) -> bool {
        self.flights
            .borrow_mut()
            .push((legacy_logical_to_surface(stand_in), target, duration_ms));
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

    /// Queue the capture the worker delivers on its own clock: what lands on
    /// the engine loop while a drag holds still and no pointer event arrives.
    pub(crate) fn queue_ready(&self, window_id: WindowId, generation: u64) {
        self.events.borrow_mut().push(SnapshotWorkerEvent::Ready {
            window_id,
            generation,
            screenshot: WindowScreenshot {
                data: vec![1],
                pixel_width: 100,
                pixel_height: 50,
                decoded_rgba: None,
            },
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
