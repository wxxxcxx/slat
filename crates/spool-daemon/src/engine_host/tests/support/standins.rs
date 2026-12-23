use super::*;
use spool_domain::{LogicalWindowId, StandInMode};

impl StandInPresenter for TestStandIns {
    fn present(&mut self, stand_in: StandIn, rect: DomainRect, _content: StandInContent) {
        self.presented.borrow_mut().insert(stand_in, rect);
    }
    fn dismiss(&mut self, stand_in: StandIn) {
        self.presented.borrow_mut().remove(&stand_in);
    }
    fn register_snapshot(&mut self, stand_in: StandIn, _target: SnapshotTarget) {
        if !self.presented.borrow().contains_key(&stand_in) {
            self.presented
                .borrow_mut()
                .insert(stand_in, DomainRect::new(0.0, 0.0, 100.0, 100.0));
        }
    }
    fn unregister_snapshot(&mut self, _stand_in: StandIn) {}
    fn animate_stand_in_frame(
        &mut self,
        _stand_in: StandIn,
        _target: Rect,
        _duration_ms: u64,
    ) -> bool {
        true
    }
}

impl EngineStandIns for TestStandIns {
    fn start(&mut self) {}
    fn stop(&mut self) {}
    fn drain_events(&mut self) {}
    fn dismiss_all(&mut self) {}
    fn retain_presented(&mut self, keep: &BTreeSet<LogicalWindowId>) {
        self.presented
            .borrow_mut()
            .retain(|id, _| keep.contains(id));
    }
    fn stand_in_rect(&self, window_id: LogicalWindowId) -> Option<DomainRect> {
        self.presented.borrow().get(&window_id).copied()
    }
    fn stand_in_at(&self, point: Point) -> Option<LogicalWindowId> {
        self.stand_in
            .filter(|(_, rect)| rect.contains(point))
            .map(|(window_id, _)| window_id)
            .or_else(|| {
                self.presented
                    .borrow()
                    .iter()
                    .find_map(|(window_id, rect)| rect.contains(point).then_some(*window_id))
            })
    }
}

#[derive(Clone, Default)]
pub(crate) struct RecordingEngineStandIns {
    pub(crate) events: Rc<RefCell<Vec<String>>>,
    /// Optional unified order timeline shared with a test writer's event log
    /// (`standin-present`/`standin-dismiss`/`standin-frame` alongside writes).
    pub(crate) timeline: Rc<RefCell<Option<Rc<RefCell<Vec<String>>>>>>,
    /// Engine window id → the platform window number Spool owns for its stand-in.
    pub(crate) presented: Rc<RefCell<BTreeMap<LogicalWindowId, WindowId>>>,
    pub(crate) presentations: Rc<RefCell<Vec<(LogicalWindowId, DomainRect, StandInContent)>>>,
    pub(crate) content: Rc<RefCell<BTreeMap<LogicalWindowId, StandInContent>>>,
    pub(crate) targets: Rc<RefCell<BTreeMap<LogicalWindowId, SnapshotTarget>>>,
    pub(crate) registered: Rc<RefCell<Vec<(LogicalWindowId, SnapshotTarget)>>>,
    /// Targets remembered by background pre-layout without starting capture.
    pub(crate) deferred_registered: Rc<RefCell<Vec<(LogicalWindowId, SnapshotTarget)>>>,
    pub(crate) frame_reads: Rc<RefCell<Vec<LogicalWindowId>>>,
    /// Injected Spool-owned platform window frames. A window absent here has
    /// no frame fact, so rect convergence skips it rather than guessing.
    pub(crate) frames: Rc<RefCell<BTreeMap<LogicalWindowId, DomainRect>>>,
    pub(crate) dismiss_all_calls: Rc<RefCell<usize>>,
    pub(crate) visible_windows: Rc<RefCell<Vec<BTreeSet<LogicalWindowId>>>>,
    pub(crate) rects: Rc<RefCell<BTreeMap<LogicalWindowId, DomainRect>>>,
    pub(crate) control_visibility: Rc<RefCell<Vec<(LogicalWindowId, bool)>>>,
    /// Every `set_mode` call in order: `(logical, mode)`.
    pub(crate) modes: Rc<RefCell<Vec<(LogicalWindowId, StandInMode)>>>,
    pub(crate) control_presentations:
        Rc<RefCell<Vec<(LogicalWindowId, StandInControlsPresentation)>>>,
    /// Every `set_transition_resize_parking_suppressed` call, in order: the
    /// transition timeline arms it while windows animate and restores it when
    /// they finish (ticket 02).
    pub(crate) transition_resize_parking_suppressed: Rc<RefCell<Vec<BTreeSet<LogicalWindowId>>>>,
    /// The stand-ins whose frame timeline the engine currently owns, and every
    /// per-tick frame it wrote to them (`set_stand_in_frame`). One timeline
    /// serves both sides of a seam (Item #155).
    pub(crate) stand_in_timelines: Rc<RefCell<BTreeSet<StandIn>>>,
    pub(crate) stand_in_frames: Rc<RefCell<Vec<(StandIn, DomainRect)>>>,
    /// One-shot AppKit animations the engine requested: `(window, target, duration_ms)`.
    pub(crate) stand_in_animations: Rc<RefCell<Vec<(StandIn, DomainRect, u64)>>>,
    /// The surface each logical window's stand-in is currently bound to.
    pub(crate) surface_bindings: Rc<RefCell<BTreeMap<LogicalWindowId, WindowId>>>,
    /// Every `rebind_surface` call in order: `(logical, new_surface)`.
    pub(crate) rebinds: Rc<RefCell<Vec<(LogicalWindowId, WindowId)>>>,
    /// Every `order_in_standin` call, in order.
    pub(crate) order_ins: Rc<RefCell<Vec<LogicalWindowId>>>,
    /// Every direct Space move call: `(logical, target_space)`.
    pub(crate) space_move_calls: Rc<RefCell<Vec<(LogicalWindowId, spool_domain::SpaceId)>>>,
    /// Whether the fake platform move/readback succeeds (default false).
    pub(crate) space_move_succeeds: Rc<RefCell<bool>>,
    /// Every zero-flash background Space presentation: (logical, target Space, rect, mode, content).
    pub(crate) present_on_space_calls: Rc<
        RefCell<
            Vec<(
                LogicalWindowId,
                spool_domain::SpaceId,
                DomainRect,
                StandInMode,
                StandInContent,
            )>,
        >,
    >,
    /// Whether `present_on_space` answers true (default false: callers must not park).
    pub(crate) present_on_space_succeeds: Rc<RefCell<bool>>,
}

impl RecordingEngineStandIns {
    /// Reset recorded stand-in flight logs after settling startup animations
    /// so post-startup test assertions only observe the action under test.
    pub(crate) fn clear_flight_recordings(&self) {
        self.events.borrow_mut().clear();
        self.presentations.borrow_mut().clear();
        self.modes.borrow_mut().clear();
        self.transition_resize_parking_suppressed
            .borrow_mut()
            .clear();
        self.stand_in_frames.borrow_mut().clear();
        self.stand_in_animations.borrow_mut().clear();
    }
}

/// Stand-in platform window numbers are derived from the engine window so a
/// test can pin the stand-in's Space in the scripted desktop.
pub(crate) fn standin_window_number(stand_in: StandIn) -> WindowId {
    WindowId(u32::try_from(stand_in.0 + 1_000).unwrap_or(u32::MAX))
}

impl RecordingEngineStandIns {
    fn record_timeline(&self, event: String) {
        if let Some(timeline) = self.timeline.borrow().as_ref() {
            timeline.borrow_mut().push(event);
        }
    }
}

impl StandInPresenter for RecordingEngineStandIns {
    fn present(&mut self, stand_in: StandIn, rect: DomainRect, content: StandInContent) {
        self.record_timeline(format!("standin-present:{}", stand_in.0));
        self.presentations
            .borrow_mut()
            .push((stand_in, rect, content.clone()));
        self.content.borrow_mut().insert(stand_in, content);
        self.rects.borrow_mut().insert(stand_in, rect);
        let mut presented = self.presented.borrow_mut();
        if presented
            .insert(stand_in, standin_window_number(stand_in))
            .is_none()
        {
            self.events
                .borrow_mut()
                .push(format!("present:{}", stand_in.0));
        }
    }

    fn present_on_space(
        &mut self,
        stand_in: StandIn,
        target_space: spool_domain::SpaceId,
        rect: DomainRect,
        mode: StandInMode,
        content: StandInContent,
    ) -> bool {
        self.record_timeline(format!("standin-present-on-space:{}", stand_in.0));
        self.present_on_space_calls.borrow_mut().push((
            stand_in,
            target_space,
            rect,
            mode,
            content,
        ));
        *self.present_on_space_succeeds.borrow()
    }

    fn order_in_standin(&mut self, stand_in: StandIn) {
        if self.presented.borrow().contains_key(&stand_in) {
            self.order_ins.borrow_mut().push(stand_in);
        }
    }

    fn move_to_space(&mut self, stand_in: StandIn, target_space: spool_domain::SpaceId) -> bool {
        self.space_move_calls
            .borrow_mut()
            .push((stand_in, target_space));
        self.presented.borrow().contains_key(&stand_in) && *self.space_move_succeeds.borrow()
    }

    /// Hides: the resident proxy (and its window number) is kept, exactly like
    /// the platform presenter after Item #170.
    fn dismiss(&mut self, stand_in: StandIn) {
        self.record_timeline(format!("standin-dismiss:{}", stand_in.0));
        self.content.borrow_mut().remove(&stand_in);
        self.targets.borrow_mut().remove(&stand_in);
        if self.presented.borrow_mut().remove(&stand_in).is_some() {
            self.events
                .borrow_mut()
                .push(format!("dismiss:{}", stand_in.0));
        }
    }

    /// Destroys the proxy (wrong-Space rebuild, window left management). The
    /// distinct event is what pins the routing: a same-Space dismissal must
    /// never say `retire` (Item #170).
    fn retire(&mut self, stand_in: StandIn) {
        self.content.borrow_mut().remove(&stand_in);
        self.targets.borrow_mut().remove(&stand_in);
        if self.presented.borrow_mut().remove(&stand_in).is_some() {
            self.events
                .borrow_mut()
                .push(format!("retire:{}", stand_in.0));
        }
    }

    fn reveal_real(&mut self, stand_in: StandIn) {
        if self.presented.borrow().contains_key(&stand_in) {
            self.events
                .borrow_mut()
                .push(format!("raise:{}", stand_in.0));
        }
    }

    fn register_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        self.targets.borrow_mut().insert(stand_in, target);
        self.registered.borrow_mut().push((stand_in, target));
    }

    fn unregister_snapshot(&mut self, stand_in: StandIn) {
        self.targets.borrow_mut().remove(&stand_in);
    }

    /// The platform window's frame, the same fact the domain reads from the
    /// real presenter. Not a rect-convergence read, so it does not touch
    /// `frame_reads`.
    fn stand_in_window_frame(&self, stand_in: StandIn) -> Option<DomainRect> {
        self.frames.borrow().get(&stand_in).copied()
    }

    fn begin_stand_in_frame_timeline(&mut self, stand_in: StandIn, _target: DomainRect) {
        self.record_timeline(format!("standin-frame:{}", stand_in.0));
        self.stand_in_timelines.borrow_mut().insert(stand_in);
    }

    fn set_stand_in_frame(&mut self, stand_in: StandIn, rect: DomainRect) -> bool {
        self.stand_in_frames.borrow_mut().push((stand_in, rect));
        true
    }

    fn animate_stand_in_frame(
        &mut self,
        stand_in: StandIn,
        target: DomainRect,
        duration_ms: u64,
    ) -> bool {
        self.stand_in_animations
            .borrow_mut()
            .push((stand_in, target, duration_ms));
        true
    }

    fn end_stand_in_frame_timeline(&mut self, stand_in: StandIn) {
        self.stand_in_timelines.borrow_mut().remove(&stand_in);
    }

    fn set_mode(&mut self, stand_in: StandIn, mode: StandInMode) {
        self.modes.borrow_mut().push((stand_in, mode));
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        self.control_visibility
            .borrow_mut()
            .push((stand_in, visible));
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        self.control_presentations
            .borrow_mut()
            .push((stand_in, controls));
    }
}

impl EngineStandIns for RecordingEngineStandIns {
    fn start(&mut self) {}
    fn stop(&mut self) {}
    fn drain_events(&mut self) {}
    fn dismiss_all(&mut self) {
        *self.dismiss_all_calls.borrow_mut() += 1;
        let ids = self.presented.borrow().keys().copied().collect::<Vec<_>>();
        for window_id in ids {
            self.dismiss(window_id);
        }
    }
    fn retain_presented(&mut self, keep: &BTreeSet<LogicalWindowId>) {
        let remove = self
            .presented
            .borrow()
            .keys()
            .copied()
            .filter(|window_id| !keep.contains(window_id))
            .collect::<Vec<_>>();
        for window_id in remove {
            self.dismiss(window_id);
        }
    }
    fn set_visible_windows(&mut self, visible: &BTreeSet<LogicalWindowId>) {
        self.visible_windows.borrow_mut().push(visible.clone());
    }
    fn register_deferred_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        self.deferred_registered
            .borrow_mut()
            .push((stand_in, target));
    }
    fn bind_identity(&mut self, logical: LogicalWindowId, surface: WindowId) {
        self.surface_bindings.borrow_mut().insert(logical, surface);
    }
    fn unbind_identity(&mut self, logical: LogicalWindowId) {
        self.surface_bindings.borrow_mut().remove(&logical);
    }
    fn rebind_surface(&mut self, logical: LogicalWindowId, new_surface: WindowId) {
        self.surface_bindings
            .borrow_mut()
            .insert(logical, new_surface);
        self.rebinds.borrow_mut().push((logical, new_surface));
    }
    fn stand_in_at(&self, point: Point) -> Option<LogicalWindowId> {
        self.rects
            .borrow()
            .iter()
            .find_map(|(window_id, rect)| rect.contains(point).then_some(*window_id))
    }
    fn stand_in_rect(&self, window_id: LogicalWindowId) -> Option<DomainRect> {
        self.rects.borrow().get(&window_id).copied()
    }
    fn standin_window_number(&self, window_id: LogicalWindowId) -> Option<WindowId> {
        self.presented.borrow().get(&window_id).copied()
    }
    fn presented_windows(&self) -> Vec<LogicalWindowId> {
        self.presented.borrow().keys().copied().collect()
    }
    fn set_transition_resize_parking_suppressed(&mut self, windows: &BTreeSet<LogicalWindowId>) {
        self.transition_resize_parking_suppressed
            .borrow_mut()
            .push(windows.clone());
    }
    fn presented_standins(&self) -> Vec<(LogicalWindowId, WindowId)> {
        self.presented
            .borrow()
            .iter()
            .map(|(window_id, number)| (*window_id, *number))
            .collect()
    }
    fn standin_content(&self, window_id: LogicalWindowId) -> Option<StandInContent> {
        self.content.borrow().get(&window_id).cloned()
    }
    fn standin_snapshot_target(&self, window_id: LogicalWindowId) -> Option<SnapshotTarget> {
        self.targets.borrow().get(&window_id).copied()
    }
    fn standin_window_frame(&self, window_id: LogicalWindowId) -> Option<DomainRect> {
        self.frame_reads.borrow_mut().push(window_id);
        self.frames.borrow().get(&window_id).copied()
    }
}
