use super::*;
use crate::identity_bridge::{legacy_logical_to_surface, legacy_surface_to_logical};

impl StandInPresenter for TestStandIns {
    fn present(&mut self, _stand_in: StandIn, _rect: DomainRect, _content: StandInContent) {}
    fn dismiss(&mut self, _stand_in: StandIn) {}
    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}
    fn unregister_snapshot(&mut self, _stand_in: StandIn) {}
}

impl EngineStandIns for TestStandIns {
    fn start(&mut self) {}
    fn stop(&mut self) {}
    fn drain_events(&mut self) {}
    fn dismiss_all(&mut self) {}
    fn retain_presented(&mut self, _keep: &BTreeSet<WindowId>) {}
    fn stand_in_at(&self, point: Point) -> Option<WindowId> {
        self.stand_in
            .filter(|(_, rect)| rect.contains(point))
            .map(|(window_id, _)| window_id)
    }
}

#[derive(Clone, Default)]
pub(crate) struct RecordingEngineStandIns {
    pub(crate) events: Rc<RefCell<Vec<String>>>,
    /// Engine window id → the platform window number Spool owns for its stand-in.
    pub(crate) presented: Rc<RefCell<BTreeMap<WindowId, WindowId>>>,
    pub(crate) presentations: Rc<RefCell<Vec<(WindowId, DomainRect, StandInContent)>>>,
    pub(crate) content: Rc<RefCell<BTreeMap<WindowId, StandInContent>>>,
    pub(crate) targets: Rc<RefCell<BTreeMap<WindowId, SnapshotTarget>>>,
    pub(crate) registered: Rc<RefCell<Vec<(WindowId, SnapshotTarget)>>>,
    pub(crate) frame_reads: Rc<RefCell<Vec<WindowId>>>,
    /// Injected Spool-owned platform window frames. A window absent here has
    /// no frame fact, so rect convergence skips it rather than guessing.
    pub(crate) frames: Rc<RefCell<BTreeMap<WindowId, DomainRect>>>,
    pub(crate) dismiss_all_calls: Rc<RefCell<usize>>,
    pub(crate) visible_windows: Rc<RefCell<Vec<BTreeSet<WindowId>>>>,
    pub(crate) rects: Rc<RefCell<BTreeMap<WindowId, DomainRect>>>,
    pub(crate) control_visibility: Rc<RefCell<Vec<(WindowId, bool)>>>,
    pub(crate) control_presentations: Rc<RefCell<Vec<(WindowId, StandInControlsPresentation)>>>,
    /// Every `set_transition_resize_parking_suppressed` call, in order: the
    /// transition timeline arms it while windows animate and restores it when
    /// they finish (ticket 02).
    pub(crate) transition_resize_parking_suppressed: Rc<RefCell<Vec<BTreeSet<WindowId>>>>,
    /// The stand-ins whose frame timeline the engine currently owns, and every
    /// per-tick frame it wrote to them (`set_stand_in_frame`). One timeline
    /// serves both sides of a seam (Item #155).
    pub(crate) stand_in_timelines: Rc<RefCell<BTreeSet<StandIn>>>,
    pub(crate) stand_in_frames: Rc<RefCell<Vec<(StandIn, DomainRect)>>>,
}

/// Stand-in platform window numbers are derived from the engine window so a
/// test can pin the stand-in's Space in the scripted desktop.
pub(crate) fn standin_window_number(stand_in: StandIn) -> WindowId {
    WindowId(u32::try_from(stand_in.0 + 1_000).unwrap_or(u32::MAX))
}

impl StandInPresenter for RecordingEngineStandIns {
    fn present(&mut self, stand_in: StandIn, rect: DomainRect, content: StandInContent) {
        self.presentations.borrow_mut().push((
            legacy_logical_to_surface(stand_in),
            rect,
            content.clone(),
        ));
        self.content
            .borrow_mut()
            .insert(legacy_logical_to_surface(stand_in), content);
        self.rects
            .borrow_mut()
            .insert(legacy_logical_to_surface(stand_in), rect);
        let mut presented = self.presented.borrow_mut();
        if presented
            .insert(
                legacy_logical_to_surface(stand_in),
                standin_window_number(stand_in),
            )
            .is_none()
        {
            self.events
                .borrow_mut()
                .push(format!("present:{}", stand_in.0));
        }
    }

    /// Hides: the resident proxy (and its window number) is kept, exactly like
    /// the platform presenter after Item #170.
    fn dismiss(&mut self, stand_in: StandIn) {
        self.content
            .borrow_mut()
            .remove(&legacy_logical_to_surface(stand_in));
        self.targets
            .borrow_mut()
            .remove(&legacy_logical_to_surface(stand_in));
        if self
            .presented
            .borrow_mut()
            .remove(&legacy_logical_to_surface(stand_in))
            .is_some()
        {
            self.events
                .borrow_mut()
                .push(format!("dismiss:{}", stand_in.0));
        }
    }

    /// Destroys the proxy (wrong-Space rebuild, window left management). The
    /// distinct event is what pins the routing: a same-Space dismissal must
    /// never say `retire` (Item #170).
    fn retire(&mut self, stand_in: StandIn) {
        self.content
            .borrow_mut()
            .remove(&legacy_logical_to_surface(stand_in));
        self.targets
            .borrow_mut()
            .remove(&legacy_logical_to_surface(stand_in));
        if self
            .presented
            .borrow_mut()
            .remove(&legacy_logical_to_surface(stand_in))
            .is_some()
        {
            self.events
                .borrow_mut()
                .push(format!("retire:{}", stand_in.0));
        }
    }

    fn reveal_real(&mut self, stand_in: StandIn) {
        if self
            .presented
            .borrow()
            .contains_key(&legacy_logical_to_surface(stand_in))
        {
            self.events
                .borrow_mut()
                .push(format!("raise:{}", stand_in.0));
        }
    }

    fn register_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        self.targets
            .borrow_mut()
            .insert(legacy_logical_to_surface(stand_in), target);
        self.registered
            .borrow_mut()
            .push((legacy_logical_to_surface(stand_in), target));
    }

    /// The platform window's frame, the same fact the domain reads from the
    /// real presenter. Not a rect-convergence read, so it does not touch
    /// `frame_reads`.
    fn stand_in_window_frame(&self, stand_in: StandIn) -> Option<DomainRect> {
        self.frames
            .borrow()
            .get(&legacy_logical_to_surface(stand_in))
            .copied()
    }

    fn begin_stand_in_frame_timeline(&mut self, stand_in: StandIn, _target: DomainRect) {
        self.stand_in_timelines.borrow_mut().insert(stand_in);
    }

    fn set_stand_in_frame(&mut self, stand_in: StandIn, rect: DomainRect) -> bool {
        self.stand_in_frames.borrow_mut().push((stand_in, rect));
        true
    }

    fn end_stand_in_frame_timeline(&mut self, stand_in: StandIn) {
        self.stand_in_timelines.borrow_mut().remove(&stand_in);
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        self.control_visibility
            .borrow_mut()
            .push((legacy_logical_to_surface(stand_in), visible));
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        self.control_presentations
            .borrow_mut()
            .push((legacy_logical_to_surface(stand_in), controls));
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
            self.dismiss(legacy_surface_to_logical(window_id));
        }
    }
    fn retain_presented(&mut self, keep: &BTreeSet<WindowId>) {
        let remove = self
            .presented
            .borrow()
            .keys()
            .copied()
            .filter(|window_id| !keep.contains(window_id))
            .collect::<Vec<_>>();
        for window_id in remove {
            self.dismiss(legacy_surface_to_logical(window_id));
        }
    }
    fn set_visible_windows(&mut self, visible: &BTreeSet<WindowId>) {
        self.visible_windows.borrow_mut().push(visible.clone());
    }
    fn stand_in_at(&self, point: Point) -> Option<WindowId> {
        self.rects
            .borrow()
            .iter()
            .find_map(|(window_id, rect)| rect.contains(point).then_some(*window_id))
    }
    fn stand_in_rect(&self, window_id: WindowId) -> Option<DomainRect> {
        self.rects.borrow().get(&window_id).copied()
    }
    fn standin_window_number(&self, window_id: WindowId) -> Option<WindowId> {
        self.presented.borrow().get(&window_id).copied()
    }
    fn presented_windows(&self) -> Vec<WindowId> {
        self.presented.borrow().keys().copied().collect()
    }
    fn set_transition_resize_parking_suppressed(&mut self, windows: &BTreeSet<WindowId>) {
        self.transition_resize_parking_suppressed
            .borrow_mut()
            .push(windows.clone());
    }
    fn presented_standins(&self) -> Vec<(WindowId, WindowId)> {
        self.presented
            .borrow()
            .iter()
            .map(|(window_id, number)| (*window_id, *number))
            .collect()
    }
    fn standin_content(&self, window_id: WindowId) -> Option<StandInContent> {
        self.content.borrow().get(&window_id).cloned()
    }
    fn standin_snapshot_target(&self, window_id: WindowId) -> Option<SnapshotTarget> {
        self.targets.borrow().get(&window_id).copied()
    }
    fn standin_window_frame(&self, window_id: WindowId) -> Option<DomainRect> {
        self.frame_reads.borrow_mut().push(window_id);
        self.frames.borrow().get(&window_id).copied()
    }
}
