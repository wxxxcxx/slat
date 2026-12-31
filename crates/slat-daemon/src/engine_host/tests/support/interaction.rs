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
    fn update_split_handles(
        &mut self,
        _placements: &[slat_platform_api::legacy::SplitHandlePlacement],
    ) {
    }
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
    pub(crate) slot_placements:
        Rc<RefCell<Vec<slat_platform_api::legacy::SlotDragHandlePlacement>>>,
    /// Simulated layer identity per Space and per split boundary. The
    /// production presenter keys its layers the same way, so an unchanged key
    /// after an update is the seam-level proof that the layer was reused
    /// instead of destroyed and recreated.
    pub(crate) slot_handle_windows: Rc<RefCell<BTreeMap<SpaceId, u64>>>,
    pub(crate) split_handle_windows: SplitHandleWindows,
    pub(crate) next_handle_window: Rc<RefCell<u64>>,
    /// Every Toast this presenter was asked to play: the target display, the
    /// text, the visible frame it is placed against and the display's own
    /// frame.
    pub(crate) toasts: Rc<RefCell<Vec<ToastRecord>>>,
    /// The resolved style each Toast was presented with, in call order.
    pub(crate) toast_specs: Rc<RefCell<Vec<slat_platform_api::legacy::ToastPresentationSpec>>>,
    /// Every display set this presenter was asked to keep Toast windows for.
    pub(crate) toast_displays: Rc<RefCell<Vec<Vec<(DisplayId, Rect)>>>>,
}

pub(crate) type ToastRecord = (DisplayId, slat_platform_api::legacy::ToastText, Rect, Rect);

pub(crate) type SplitHandleWindowKey = (SpaceId, slat_platform_api::legacy::NodeId, usize);

pub(crate) type SplitHandleWindows = Rc<RefCell<BTreeMap<SplitHandleWindowKey, u64>>>;

pub(crate) type RecordedPlacements = Rc<
    RefCell<
        Vec<(
            SpaceId,
            Vec<slat_platform_api::legacy::SplitHandlePlacement>,
        )>,
    >,
>;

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
        placement: Option<slat_platform_api::legacy::SlotDragHandlePlacement>,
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
        placement: Option<slat_platform_api::legacy::SlotDragHandlePlacement>,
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

    fn update_split_handles(
        &mut self,
        placements: &[slat_platform_api::legacy::SplitHandlePlacement],
    ) {
        self.calls.borrow_mut().push((SpaceId(0), placements.len()));
    }
    fn update_split_handles_for_space(
        &mut self,
        space: SpaceId,
        placements: &[slat_platform_api::legacy::SplitHandlePlacement],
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
    fn present_toast(
        &mut self,
        display: &DisplayId,
        display_frame: Rect,
        visible_frame: Rect,
        text: &slat_platform_api::legacy::ToastText,
        spec: &slat_platform_api::legacy::ToastPresentationSpec,
    ) {
        self.toast_specs.borrow_mut().push(*spec);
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

/// Adapts the two legacy test presentation ports to the daemon's single
/// `Presentation` seam. Every sync forwards in the same order the daemon used
/// to call them, so the recorded events stay comparable.
pub(crate) struct DualPresentation {
    backdrop: Box<dyn BackdropPresenting>,
    interaction: Box<dyn InteractionPresenting>,
}

impl DualPresentation {
    pub(crate) fn new(
        backdrop: Box<dyn BackdropPresenting>,
        interaction: Box<dyn InteractionPresenting>,
    ) -> Self {
        Self {
            backdrop,
            interaction,
        }
    }

    fn domain_text(text: &slat_platform_api::ToastText) -> slat_platform_api::legacy::ToastText {
        let level = match text.level {
            slat_platform_api::ToastLevel::Info => slat_platform_api::legacy::ToastLevel::Info,
            slat_platform_api::ToastLevel::Success => {
                slat_platform_api::legacy::ToastLevel::Success
            }
            slat_platform_api::ToastLevel::Warning => {
                slat_platform_api::legacy::ToastLevel::Warning
            }
            slat_platform_api::ToastLevel::Error => slat_platform_api::legacy::ToastLevel::Error,
        };
        slat_platform_api::legacy::ToastText {
            primary: text.primary.clone(),
            secondary: text.secondary.clone(),
            level,
            duration_ms: text.duration_ms,
        }
    }

    fn domain_color(
        color: slat_platform_api::ToastColor,
    ) -> slat_platform_api::legacy::BackdropColor {
        use slat_platform_api::legacy::{BackdropColor, PresentationColor};
        match color {
            slat_platform_api::ToastColor::None => BackdropColor::None,
            slat_platform_api::ToastColor::White => {
                BackdropColor::Semantic(PresentationColor::White)
            }
            slat_platform_api::ToastColor::Label => {
                BackdropColor::Semantic(PresentationColor::Label)
            }
            slat_platform_api::ToastColor::Accent => {
                BackdropColor::Semantic(PresentationColor::Accent)
            }
            slat_platform_api::ToastColor::Rgba(r, g, b, a) => BackdropColor::Rgba(r, g, b, a),
        }
    }

    fn domain_toast_spec(
        spec: &slat_platform_api::ToastSpec,
    ) -> slat_platform_api::legacy::ToastPresentationSpec {
        use slat_platform_api::legacy::{ToastEasing, ToastPosition};
        let position = match spec.position {
            slat_platform_api::ToastPosition::TopLeft => ToastPosition::TopLeft,
            slat_platform_api::ToastPosition::TopCenter => ToastPosition::TopCenter,
            slat_platform_api::ToastPosition::TopRight => ToastPosition::TopRight,
            slat_platform_api::ToastPosition::Center => ToastPosition::Center,
            slat_platform_api::ToastPosition::BottomLeft => ToastPosition::BottomLeft,
            slat_platform_api::ToastPosition::BottomCenter => ToastPosition::BottomCenter,
            slat_platform_api::ToastPosition::BottomRight => ToastPosition::BottomRight,
        };
        let easing = match spec.easing {
            slat_platform_api::ToastEasing::Linear => ToastEasing::Linear,
            slat_platform_api::ToastEasing::EaseOut => ToastEasing::EaseOut,
        };
        slat_platform_api::legacy::ToastPresentationSpec {
            color: Self::domain_color(spec.color),
            background: Self::domain_color(spec.background),
            background_alpha: spec.background_alpha,
            corner_radius: spec.corner_radius,
            padding_x: spec.padding_x,
            padding_y: spec.padding_y,
            shadow: slat_platform_api::legacy::ToastShadowSpec {
                enabled: spec.shadow.enabled,
                opacity: spec.shadow.opacity,
                radius: spec.shadow.radius,
                offset_y: spec.shadow.offset_y,
            },
            stroke: slat_platform_api::legacy::ToastStrokeSpec {
                color: Self::domain_color(spec.stroke.color),
                width: spec.stroke.width,
            },
            duration_ms: spec.duration_ms,
            fade_ms: spec.fade_ms,
            position,
            top_inset: spec.top_inset,
            edge_inset: spec.edge_inset,
            stack_gap: spec.stack_gap,
            font_size_ratio: spec.font_size_ratio,
            min_font_size: spec.min_font_size,
            line_height_ratio: spec.line_height_ratio,
            width_ratio: spec.width_ratio,
            easing,
        }
    }
}

impl slat_platform_api::Presentation for DualPresentation {
    fn sync_backdrop(&mut self, space: Option<SpaceId>, surfaces: &[BackdropSurface]) {
        self.backdrop.present(space, surfaces);
    }

    fn sync_slot_drag_handle(
        &mut self,
        space: SpaceId,
        placement: Option<slat_platform_api::SlotDragHandlePlacement>,
    ) {
        self.interaction
            .update_slot_drag_handle_for_space(space, placement);
    }

    fn sync_split_handles(
        &mut self,
        space: SpaceId,
        placements: &[slat_platform_api::SplitHandlePlacement],
    ) {
        self.interaction
            .update_split_handles_for_space(space, placements);
    }

    fn sync_toast_displays(&mut self, displays: &[slat_platform_api::ToastDisplayAnchor]) {
        let anchors: Vec<(DisplayId, Rect)> = displays
            .iter()
            .map(|anchor| (anchor.display.clone(), anchor.display_frame))
            .collect();
        self.interaction.sync_toast_displays(&anchors);
    }

    fn clear_interaction(&mut self) {
        self.interaction.clear_interaction_presentation();
    }

    fn retain_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        self.backdrop.retain_spaces(spaces);
        self.interaction.retain_split_handle_spaces(spaces);
    }

    fn set_cursor(&mut self, cursor: PointerCursor) {
        self.interaction.set_cursor(cursor);
    }

    fn present_toast(
        &mut self,
        display: &DisplayId,
        frame: slat_platform_api::ToastFrame,
        text: &slat_platform_api::ToastText,
        spec: &slat_platform_api::ToastSpec,
    ) {
        let text = Self::domain_text(text);
        let spec = Self::domain_toast_spec(spec);
        self.interaction.present_toast(
            display,
            frame.display_frame,
            frame.visible_frame,
            &text,
            &spec,
        );
    }

    fn set_standin_controls_enabled(&mut self, _enabled: bool) {}
}
