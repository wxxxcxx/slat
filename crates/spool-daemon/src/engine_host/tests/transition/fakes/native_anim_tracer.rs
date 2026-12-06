//! Recording stand-ins for the engine's stand-in frame timelines (Item #155).

use super::super::super::*;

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
    pub(crate) cancels: Rc<RefCell<Vec<WindowId>>>,
}

impl FlightRecordingStandIns {
    pub(crate) fn new(inner: RecordingEngineStandIns) -> Self {
        Self {
            inner,
            flights: Rc::new(RefCell::new(Vec::new())),
            frames: Rc::new(RefCell::new(Vec::new())),
            cancels: Rc::new(RefCell::new(Vec::new())),
        }
    }

    /// Every started cover timeline so far: `(window, target rect,
    /// duration_ms)`. The duration is the shared timeline spec's — there is no
    /// per-flight duration any more (ADR-0046, Item #155).
    pub(crate) fn flights(&self) -> std::cell::Ref<'_, Vec<(WindowId, DomainRect, u64)>> {
        self.flights.borrow()
    }

    /// Every per-tick stand-in frame write so far.
    pub(crate) fn frames(&self) -> std::cell::Ref<'_, Vec<(WindowId, DomainRect)>> {
        self.frames.borrow()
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

    fn reveal_real(&mut self, stand_in: StandIn) {
        self.inner.reveal_real(stand_in);
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        self.inner.set_controls_visible(stand_in, visible);
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        self.inner.present_controls(stand_in, controls);
    }

    fn present_control_menu(
        &mut self,
        stand_in: StandIn,
        menu: Option<StandInControlMenuPresentation>,
    ) {
        self.inner.present_control_menu(stand_in, menu);
    }

    fn register_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        self.inner.register_snapshot(stand_in, target);
    }

    fn begin_stand_in_frame_timeline(&mut self, stand_in: StandIn, target: DomainRect) {
        self.flights.borrow_mut().push((
            stand_in,
            target,
            spool_domain::FRAME_ANIMATION_DURATION.as_millis() as u64,
        ));
        self.inner.begin_stand_in_frame_timeline(stand_in, target);
    }

    fn set_stand_in_frame(&mut self, stand_in: StandIn, rect: DomainRect) -> bool {
        self.frames.borrow_mut().push((stand_in, rect));
        self.inner.set_stand_in_frame(stand_in, rect)
    }

    fn end_stand_in_frame_timeline(&mut self, stand_in: StandIn) {
        self.cancels.borrow_mut().push(stand_in);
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

    fn retain_presented(&mut self, keep: &BTreeSet<WindowId>) {
        self.inner.retain_presented(keep);
    }

    fn set_visible_windows(&mut self, visible: &BTreeSet<WindowId>) {
        self.inner.set_visible_windows(visible);
    }

    fn stand_in_at(&self, point: Point) -> Option<WindowId> {
        self.inner.stand_in_at(point)
    }

    fn stand_in_rect(&self, window_id: WindowId) -> Option<DomainRect> {
        self.inner.stand_in_rect(window_id)
    }

    fn standin_window_number(&self, window_id: WindowId) -> Option<WindowId> {
        self.inner.standin_window_number(window_id)
    }

    fn presented_windows(&self) -> Vec<WindowId> {
        self.inner.presented_windows()
    }

    fn set_transition_resize_parking_suppressed(&mut self, windows: &BTreeSet<WindowId>) {
        self.inner.set_transition_resize_parking_suppressed(windows);
    }

    fn presented_standins(&self) -> Vec<(WindowId, WindowId)> {
        self.inner.presented_standins()
    }

    fn standin_content(&self, window_id: WindowId) -> Option<StandInContent> {
        self.inner.standin_content(window_id)
    }

    fn standin_snapshot_target(&self, window_id: WindowId) -> Option<SnapshotTarget> {
        self.inner.standin_snapshot_target(window_id)
    }

    fn standin_window_frame(&self, window_id: WindowId) -> Option<DomainRect> {
        self.inner.standin_window_frame(window_id)
    }
}
