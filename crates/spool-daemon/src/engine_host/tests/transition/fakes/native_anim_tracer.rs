//! Recording stand-ins with an AppKit-flight mailbox (native park path).

use super::super::super::*;

/// Recording stand-ins with an AppKit-flight mailbox.
///
/// [`RecordingEngineStandIns`] owns every presentation recording; this
/// wrapper adds the three animation-primitive recordings the native park
/// path exercises (ADR-0044 §2): one animation call per flight, the
/// cancel that precedes it, and simulated `NSAnimationContext`
/// completions draining through the same mailbox the platform's
/// completion handler feeds between engine-loop iterations (ADR-0014).
#[derive(Clone, Default)]
pub(crate) struct FlightRecordingStandIns {
    /// The shared recording fixture; tests assert against its public
    /// `Rc<RefCell<..>>` fields directly.
    pub inner: RecordingEngineStandIns,
    pub(crate) flights: Rc<RefCell<Vec<(WindowId, DomainRect, u64)>>>,
    pub(crate) cancels: Rc<RefCell<Vec<WindowId>>>,
    pub(crate) completions: Rc<RefCell<Vec<WindowId>>>,
}

impl FlightRecordingStandIns {
    pub(crate) fn new(inner: RecordingEngineStandIns) -> Self {
        Self {
            inner,
            flights: Rc::new(RefCell::new(Vec::new())),
            cancels: Rc::new(RefCell::new(Vec::new())),
            completions: Rc::new(RefCell::new(Vec::new())),
        }
    }

    /// Every animation call so far: `(window, target rect, duration_ms)`.
    pub(crate) fn flights(&self) -> std::cell::Ref<'_, Vec<(WindowId, DomainRect, u64)>> {
        self.flights.borrow()
    }

    /// Every cancel call so far, in order.
    pub(crate) fn cancels(&self) -> std::cell::Ref<'_, Vec<WindowId>> {
        self.cancels.borrow()
    }

    /// Simulate the platform completion handler firing for these
    /// stand-ins between engine-loop boundaries.
    pub(crate) fn complete(&self, stand_ins: &[WindowId]) {
        self.completions.borrow_mut().extend_from_slice(stand_ins);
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

    fn animate_stand_in_frame(
        &mut self,
        stand_in: StandIn,
        rect: DomainRect,
        duration_ms: u64,
    ) -> bool {
        self.flights
            .borrow_mut()
            .push((stand_in, rect, duration_ms));
        true
    }

    fn cancel_stand_in_animation(&mut self, stand_in: StandIn) {
        self.cancels.borrow_mut().push(stand_in);
    }

    fn drain_completed_stand_in_animations(&mut self) -> Vec<StandIn> {
        std::mem::take(&mut *self.completions.borrow_mut())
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
