use super::*;

impl BackdropPresenting for TestBackdrop {
    fn present(&mut self, space: Option<SpaceId>, surfaces: &[BackdropSurface]) {
        let mut world = self.0.borrow_mut();
        world
            .backdrop
            .push((!surfaces.is_empty()).then(|| surfaces.to_vec()));
        world.backdrop_spaces.push(space);
    }

    fn retain_spaces(&mut self, _spaces: &BTreeSet<SpaceId>) {}
}

pub(crate) struct NullBackdrop;

impl BackdropPresenting for NullBackdrop {
    fn present(&mut self, _space: Option<SpaceId>, _surfaces: &[BackdropSurface]) {}

    fn retain_spaces(&mut self, _spaces: &BTreeSet<SpaceId>) {}
}

#[derive(Default)]
pub(crate) struct TestInteraction;

impl InteractionPresenting for TestInteraction {
    fn update_split_handles(&mut self, _placements: &[spool_domain::SplitHandlePlacement]) {}
    fn set_cursor(&mut self, _cursor: PointerCursor) {}
}

#[derive(Clone, Default)]
pub(crate) struct RecordingInteraction {
    pub(crate) calls: Rc<RefCell<Vec<(SpaceId, usize)>>>,
    pub(crate) events: Rc<RefCell<Vec<String>>>,
    pub(crate) retained: Rc<RefCell<Vec<BTreeSet<SpaceId>>>>,
    pub(crate) placements: RecordedPlacements,
    /// The Slot Drag Handle placements this presenter last received per Space,
    /// including the daemon-computed visible difference (ADR-0043 §2).
    pub(crate) slot_placements: Rc<RefCell<Vec<spool_domain::SlotDragHandlePlacement>>>,
    /// Simulated layer identity per Space and per split boundary. The
    /// production presenter keys its layers the same way, so an unchanged key
    /// after an update is the seam-level proof that the layer was reused
    /// instead of destroyed and recreated.
    pub(crate) slot_handle_windows: Rc<RefCell<BTreeMap<SpaceId, u64>>>,
    pub(crate) split_handle_windows: SplitHandleWindows,
    pub(crate) next_handle_window: Rc<RefCell<u64>>,
    /// Every focus ring this presenter was asked to play: the Space, the
    /// window, the live frame and the corner radius.
    pub(crate) focus_rings: Rc<RefCell<Vec<(SpaceId, WindowId, Rect, f64)>>>,
    /// Every Toast this presenter was asked to play: the target display, the
    /// text, the visible frame it is placed against and the display's own
    /// frame.
    pub(crate) toasts: Rc<RefCell<Vec<ToastRecord>>>,
    /// Every display set this presenter was asked to keep Toast windows for.
    pub(crate) toast_displays: Rc<RefCell<Vec<Vec<(DisplayId, Rect)>>>>,
}

pub(crate) type ToastRecord = (DisplayId, spool_domain::ToastText, Rect, Rect);

pub(crate) type SplitHandleWindowKey = (SpaceId, spool_domain::NodeId, usize);

pub(crate) type SplitHandleWindows = Rc<RefCell<BTreeMap<SplitHandleWindowKey, u64>>>;

pub(crate) type RecordedPlacements =
    Rc<RefCell<Vec<(SpaceId, Vec<spool_domain::SplitHandlePlacement>)>>>;

impl RecordingInteraction {
    pub(crate) fn next_handle_window(&self) -> u64 {
        let mut next = self.next_handle_window.borrow_mut();
        *next += 1;
        *next
    }

    pub(crate) fn slot_handle_window(&self, space: SpaceId) -> Option<u64> {
        self.slot_handle_windows.borrow().get(&space).copied()
    }

    pub(crate) fn has_split_handles_for(&self, space: SpaceId) -> bool {
        self.split_handle_windows
            .borrow()
            .keys()
            .any(|key| key.0 == space)
    }
}

impl InteractionPresenting for RecordingInteraction {
    fn update_slot_drag_handle(
        &mut self,
        placement: Option<spool_domain::SlotDragHandlePlacement>,
    ) {
        match placement {
            Some(placement) => {
                let space = placement.space_id;
                self.update_slot_drag_handle_for_space(space, Some(placement));
            }
            None => self
                .events
                .borrow_mut()
                .push("slot-handle-hide:legacy".into()),
        }
    }

    fn update_slot_drag_handle_for_space(
        &mut self,
        space: SpaceId,
        placement: Option<spool_domain::SlotDragHandlePlacement>,
    ) {
        match placement {
            Some(placement) => {
                self.slot_placements.borrow_mut().push(placement.clone());
                let window = {
                    let mut windows = self.slot_handle_windows.borrow_mut();
                    if let Some(window) = windows.get(&space) {
                        *window
                    } else {
                        let window = self.next_handle_window();
                        windows.insert(space, window);
                        window
                    }
                };
                self.events.borrow_mut().push(format!(
                    "slot-handle:{}:{}:{}:{}",
                    space.0, window, placement.source_window.0, placement.source_slot
                ));
            }
            None => self
                .events
                .borrow_mut()
                .push(format!("slot-handle-hide:{}", space.0)),
        }
    }

    fn update_split_handles(&mut self, placements: &[spool_domain::SplitHandlePlacement]) {
        self.calls.borrow_mut().push((SpaceId(0), placements.len()));
    }
    fn update_split_handles_for_space(
        &mut self,
        space: SpaceId,
        placements: &[spool_domain::SplitHandlePlacement],
    ) {
        let active: BTreeSet<_> = placements
            .iter()
            .map(|placement| (space, placement.split_id, placement.left_child_index))
            .collect();
        let removed: Vec<_> = self
            .split_handle_windows
            .borrow()
            .keys()
            .filter(|key| key.0 == space && !active.contains(*key))
            .copied()
            .collect();
        for key in removed {
            self.split_handle_windows.borrow_mut().remove(&key);
            self.events.borrow_mut().push(format!(
                "split-handle-destroy:{}:{}:{}",
                space.0, key.1.0, key.2
            ));
        }
        for placement in placements {
            let key = (space, placement.split_id, placement.left_child_index);
            if !self.split_handle_windows.borrow().contains_key(&key) {
                let window = self.next_handle_window();
                self.split_handle_windows.borrow_mut().insert(key, window);
            }
        }
        self.calls.borrow_mut().push((space, placements.len()));
        self.placements
            .borrow_mut()
            .push((space, placements.to_vec()));
    }
    fn clear_interaction_presentation(&mut self) {
        self.events.borrow_mut().push("clear-presentation".into());
    }

    fn retain_split_handle_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        self.retained.borrow_mut().push(spaces.clone());
        self.events
            .borrow_mut()
            .push(format!("retain:{}", spaces.len()));
        let removed_slots: Vec<_> = self
            .slot_handle_windows
            .borrow()
            .keys()
            .filter(|space| !spaces.contains(space))
            .copied()
            .collect();
        for space in removed_slots {
            self.slot_handle_windows.borrow_mut().remove(&space);
            self.events
                .borrow_mut()
                .push(format!("slot-handle-destroy:{}", space.0));
        }
        let removed_splits: Vec<_> = self
            .split_handle_windows
            .borrow()
            .keys()
            .filter(|key| !spaces.contains(&key.0))
            .copied()
            .collect();
        for key in removed_splits {
            self.split_handle_windows.borrow_mut().remove(&key);
            self.events.borrow_mut().push(format!(
                "split-handle-destroy:{}:{}:{}",
                key.0.0, key.1.0, key.2
            ));
        }
    }
    fn play_focus_ring(
        &mut self,
        space: SpaceId,
        window: WindowId,
        frame: Rect,
        corner_radius: f64,
        _spec: &spool_domain::FocusRingPresentationSpec,
    ) {
        self.focus_rings
            .borrow_mut()
            .push((space, window, frame, corner_radius));
    }

    fn present_toast(
        &mut self,
        display: &DisplayId,
        display_frame: Rect,
        visible_frame: Rect,
        text: &spool_domain::ToastText,
        _spec: &spool_domain::ToastPresentationSpec,
    ) {
        self.toasts.borrow_mut().push((
            display.clone(),
            text.clone(),
            visible_frame,
            display_frame,
        ));
    }

    fn sync_toast_displays(&mut self, displays: &[(DisplayId, Rect)]) {
        self.toast_displays.borrow_mut().push(displays.to_vec());
    }

    fn set_cursor(&mut self, cursor: PointerCursor) {
        self.events.borrow_mut().push(format!("cursor:{cursor:?}"));
    }
}

#[derive(Clone, Default)]
pub(crate) struct TestObserver {
    pub(crate) calls: Rc<RefCell<Vec<Vec<ProcessId>>>>,
    pub(crate) starts: Rc<RefCell<usize>>,
    pub(crate) stops: Rc<RefCell<usize>>,
    pub(crate) reregisters: Rc<RefCell<usize>>,
    pub(crate) event_calls: Rc<RefCell<Vec<ProcessId>>>,
    pub(crate) event_failures: Rc<RefCell<BTreeMap<ProcessId, String>>>,
}
