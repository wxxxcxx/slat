use super::*;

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
    pub(crate) control_menus: Rc<RefCell<Vec<RecordedControlMenu>>>,
    pub(crate) control_grace: Rc<RefCell<BTreeSet<WindowId>>>,
    /// Every `set_transition_resize_parking_suppressed` call, in order: the
    /// transition timeline arms it while windows animate and restores it when
    /// they finish (ticket 02).
    pub(crate) transition_resize_parking_suppressed: Rc<RefCell<Vec<BTreeSet<WindowId>>>>,
    /// Stand-ins with a started AppKit flight (ticket 04). The fake AppKit
    /// completes every flight between engine boundaries: `animate_stand_in_frame`
    /// records the flight, and the next drain reports it completed.
    pub(crate) flights: Rc<RefCell<BTreeSet<StandIn>>>,
}

pub(crate) type RecordedControlMenu = (WindowId, Option<StandInControlMenuPresentation>);

/// Stand-in platform window numbers are derived from the engine window so a
/// test can pin the stand-in's Space in the scripted desktop.
pub(crate) fn standin_window_number(stand_in: StandIn) -> WindowId {
    WindowId(stand_in.0 + 1_000)
}

impl StandInPresenter for RecordingEngineStandIns {
    fn present(&mut self, stand_in: StandIn, rect: DomainRect, content: StandInContent) {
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

    fn dismiss(&mut self, stand_in: StandIn) {
        self.content.borrow_mut().remove(&stand_in);
        self.targets.borrow_mut().remove(&stand_in);
        if self.presented.borrow_mut().remove(&stand_in).is_some() {
            self.events
                .borrow_mut()
                .push(format!("dismiss:{}", stand_in.0));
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

    fn animate_stand_in_frame(
        &mut self,
        stand_in: StandIn,
        _rect: DomainRect,
        _duration_ms: u64,
    ) -> bool {
        self.flights.borrow_mut().insert(stand_in);
        true
    }

    fn cancel_stand_in_animation(&mut self, stand_in: StandIn) {
        self.flights.borrow_mut().remove(&stand_in);
    }

    fn drain_completed_stand_in_animations(&mut self) -> Vec<StandIn> {
        std::mem::take(&mut *self.flights.borrow_mut())
            .into_iter()
            .collect()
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

    fn present_control_menu(
        &mut self,
        stand_in: StandIn,
        menu: Option<StandInControlMenuPresentation>,
    ) {
        self.control_menus.borrow_mut().push((stand_in, menu));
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
    fn retain_presented(&mut self, keep: &BTreeSet<WindowId>) {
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
    fn set_control_grace(&mut self, windows: &BTreeSet<WindowId>) {
        *self.control_grace.borrow_mut() = windows.clone();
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
