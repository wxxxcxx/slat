//! Recording stand-ins for the engine's stand-in frame timelines (Item #155).

use super::super::super::*;
use crate::test_support_ids::legacy_logical_to_surface;
use slat_platform_api::legacy::{LogicalWindowId, StandInMode};

/// Recording stand-ins with the stand-in timeline recordings.
///
/// [`RecordingEngineStandIns`] owns every presentation recording; this
/// wrapper adds the timeline recordings a park-path test asserts against:
/// every started cover timeline (window, target, the shared spec's duration),
/// every per-tick frame the engine wrote, and every timeline end. There is no
/// completion mailbox any more: the engine's frame animator ends the timeline
/// itself, so a test finishes flights by advancing the animator
/// (`settle_frame_animations`) rather than by faking a platform callback.
#[derive(Clone, Default)]
pub(crate) struct FlightRecordingStandIns {
    /// The shared recording fixture; tests assert against its public
    /// `Rc<RefCell<..>>` fields directly.
    pub inner: RecordingEngineStandIns,
    pub(crate) flights: Rc<RefCell<Vec<(WindowId, DomainRect, u64)>>>,
    pub(crate) frames: Rc<RefCell<Vec<(WindowId, DomainRect)>>>,
    pub(crate) animations: Rc<RefCell<Vec<(WindowId, DomainRect, u64)>>>,
    pub(crate) cancels: Rc<RefCell<Vec<WindowId>>>,
}

impl FlightRecordingStandIns {
    pub(crate) fn new(inner: RecordingEngineStandIns) -> Self {
        Self {
            inner,
            flights: Rc::new(RefCell::new(Vec::new())),
            frames: Rc::new(RefCell::new(Vec::new())),
            animations: Rc::new(RefCell::new(Vec::new())),
            cancels: Rc::new(RefCell::new(Vec::new())),
        }
    }

    pub(crate) fn clear_flight_recordings(&self) {
        self.inner.clear_flight_recordings();
        self.flights.borrow_mut().clear();
        self.frames.borrow_mut().clear();
        self.animations.borrow_mut().clear();
        self.cancels.borrow_mut().clear();
    }

    /// Every started cover timeline so far: `(window, target rect,
    /// duration_ms)`. The duration is the shared timeline spec's — there is no
    /// per-flight duration any more (ADR-0046, Item #155).
    pub(crate) fn flights(&self) -> std::cell::Ref<'_, Vec<(WindowId, DomainRect, u64)>> {
        self.flights.borrow()
    }

    /// Every timeline end so far, in order (landed, cancelled or
    /// interrupted).
    pub(crate) fn cancels(&self) -> std::cell::Ref<'_, Vec<WindowId>> {
        self.cancels.borrow()
    }
}

impl StandInPresenter for FlightRecordingStandIns {
    fn present(&mut self, stand_in: StandIn, rect: DomainRect, content: StandInContent) {
        self.inner.present(stand_in, rect, content);
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        self.inner.dismiss(stand_in);
    }

    fn set_mode(&mut self, stand_in: StandIn, mode: StandInMode) {
        self.inner.set_mode(stand_in, mode);
    }

    fn reveal_real(&mut self, stand_in: StandIn) {
        self.inner.reveal_real(stand_in);
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        self.inner.set_controls_visible(stand_in, visible);
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        self.inner.present_controls(stand_in, controls);
    }

    fn register_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        self.inner.register_snapshot(stand_in, target);
    }

    fn unregister_snapshot(&mut self, stand_in: StandIn) {
        self.inner.unregister_snapshot(stand_in);
    }

    fn begin_stand_in_frame_timeline(&mut self, stand_in: StandIn, target: DomainRect) {
        self.flights.borrow_mut().push((
            legacy_logical_to_surface(stand_in),
            target,
            u64::from(pinned_transition_mechanism_config().layout_transition_duration_ms),
        ));
        self.inner.begin_stand_in_frame_timeline(stand_in, target);
    }

    fn set_stand_in_frame(&mut self, stand_in: StandIn, rect: DomainRect) -> bool {
        self.frames
            .borrow_mut()
            .push((legacy_logical_to_surface(stand_in), rect));
        self.inner.set_stand_in_frame(stand_in, rect)
    }

    fn begin_stand_in_flight(
        &mut self,
        stand_in: StandIn,
        target: DomainRect,
        duration_ms: u64,
    ) -> bool {
        self.animations.borrow_mut().push((
            legacy_logical_to_surface(stand_in),
            target,
            duration_ms,
        ));
        self.inner
            .begin_stand_in_flight(stand_in, target, duration_ms)
    }

    fn stand_in_window_number(&self, stand_in: StandIn) -> Option<LogicalWindowId> {
        self.inner.stand_in_window_number(stand_in)
    }

    fn stand_in_window_frame(&self, stand_in: StandIn) -> Option<DomainRect> {
        self.inner.stand_in_window_frame(stand_in)
    }

    fn end_stand_in_frame_timeline(&mut self, stand_in: StandIn) {
        self.cancels
            .borrow_mut()
            .push(legacy_logical_to_surface(stand_in));
        self.inner.end_stand_in_frame_timeline(stand_in);
    }
}

impl FlightRecordingStandIns {
    pub(crate) fn presented_windows(&self) -> Vec<LogicalWindowId> {
        self.inner.presented_windows()
    }
}

impl From<FlightRecordingStandIns> for StandInHost {
    fn from(presenter: FlightRecordingStandIns) -> Self {
        let snapshots = RecordingPresenterSnapshots {
            targets: Rc::clone(&presenter.inner.targets),
            registered: Rc::clone(&presenter.inner.registered),
        };
        StandInHost::for_test(presenter).with_snapshots(snapshots)
    }
}
