//! Recording stand-ins for the engine's stand-in frame timelines (Item #155).

use super::super::super::*;
use crate::test_support_ids::legacy_logical_to_surface;
use spool_domain::{LogicalWindowId, StandInMode};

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

    fn animate_stand_in_frame(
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
            .animate_stand_in_frame(stand_in, target, duration_ms)
    }

    fn end_stand_in_frame_timeline(&mut self, stand_in: StandIn) {
        self.cancels
            .borrow_mut()
            .push(legacy_logical_to_surface(stand_in));
        self.inner.end_stand_in_frame_timeline(stand_in);
    }
}

impl EngineStandIns for FlightRecordingStandIns {
    fn start(&mut self) {
        self.inner.start();
    }

    fn stop(&mut self) {
        self.inner.stop();
    }

    fn drain_events(&mut self) {
        self.inner.drain_events();
    }

    fn dismiss_all(&mut self) {
        self.inner.dismiss_all();
    }

    fn retain_presented(&mut self, keep: &BTreeSet<LogicalWindowId>) {
        self.inner.retain_presented(keep);
    }

    fn set_visible_windows(&mut self, visible: &BTreeSet<LogicalWindowId>) {
        self.inner.set_visible_windows(visible);
    }

    fn stand_in_at(&self, point: Point) -> Option<LogicalWindowId> {
        self.inner.stand_in_at(point)
    }

    fn stand_in_rect(&self, window_id: LogicalWindowId) -> Option<DomainRect> {
        self.inner.stand_in_rect(window_id)
    }

    fn standin_window_number(&self, window_id: LogicalWindowId) -> Option<WindowId> {
        self.inner.standin_window_number(window_id)
    }

    fn presented_windows(&self) -> Vec<LogicalWindowId> {
        self.inner.presented_windows()
    }

    fn set_transition_resize_parking_suppressed(&mut self, windows: &BTreeSet<LogicalWindowId>) {
        self.inner.set_transition_resize_parking_suppressed(windows);
    }

    fn presented_standins(&self) -> Vec<(LogicalWindowId, WindowId)> {
        self.inner.presented_standins()
    }

    fn standin_content(&self, window_id: LogicalWindowId) -> Option<StandInContent> {
        self.inner.standin_content(window_id)
    }

    fn standin_snapshot_target(&self, window_id: LogicalWindowId) -> Option<SnapshotTarget> {
        self.inner.standin_snapshot_target(window_id)
    }

    fn standin_window_frame(&self, window_id: LogicalWindowId) -> Option<DomainRect> {
        self.inner.standin_window_frame(window_id)
    }
}
