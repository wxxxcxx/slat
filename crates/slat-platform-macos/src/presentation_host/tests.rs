use super::MacosPresentation;
use slat_core::{DisplayId, NodeId, Rect, SpaceId, SplitOrientation};
use slat_platform_api::legacy::{
    BackdropPresenting, InteractionPresenting, ToastPresentationSpec, ToastText,
};
use slat_platform_api::{
    BackdropState, BackdropSurface, BackdropSurfaceKey, PointerCursor, Presentation,
    SlotDragHandlePlacement, SplitDividerState, SplitHandlePlacement, ToastDisplayAnchor,
    ToastFrame, ToastSpec, ToastText as ApiToastText,
};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

#[derive(Default)]
struct Calls {
    backdrops: Vec<(Option<SpaceId>, Vec<BackdropSurface>)>,
    retained_backdrop: Vec<BTreeSet<SpaceId>>,
    slot_handles: Vec<(SpaceId, Option<SlotDragHandlePlacement>)>,
    split_handles: Vec<(SpaceId, Vec<SplitHandlePlacement>)>,
    retained_interaction: Vec<BTreeSet<SpaceId>>,
    toast_displays: Vec<Vec<(DisplayId, Rect)>>,
    toasts: Vec<(DisplayId, Rect, Rect, ToastText, ToastPresentationSpec)>,
    cleared: usize,
    cursors: Vec<PointerCursor>,
}

#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Calls>>);

impl BackdropPresenting for Recorder {
    fn present(&mut self, space: Option<SpaceId>, surfaces: &[BackdropSurface]) {
        self.0
            .borrow_mut()
            .backdrops
            .push((space, surfaces.to_vec()));
    }
    fn retain_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        self.0.borrow_mut().retained_backdrop.push(spaces.clone());
    }
}

impl InteractionPresenting for Recorder {
    fn update_slot_drag_handle_for_space(
        &mut self,
        space: SpaceId,
        placement: Option<SlotDragHandlePlacement>,
    ) {
        self.0.borrow_mut().slot_handles.push((space, placement));
    }
    fn update_split_handles(&mut self, _placements: &[SplitHandlePlacement]) {}
    fn update_split_handles_for_space(
        &mut self,
        space: SpaceId,
        placements: &[SplitHandlePlacement],
    ) {
        self.0
            .borrow_mut()
            .split_handles
            .push((space, placements.to_vec()));
    }
    fn clear_interaction_presentation(&mut self) {
        self.0.borrow_mut().cleared += 1;
    }
    fn present_toast(
        &mut self,
        display: &DisplayId,
        display_frame: Rect,
        visible_frame: Rect,
        text: &ToastText,
        spec: &ToastPresentationSpec,
    ) {
        self.0.borrow_mut().toasts.push((
            display.clone(),
            display_frame,
            visible_frame,
            text.clone(),
            *spec,
        ));
    }
    fn sync_toast_displays(&mut self, displays: &[(DisplayId, Rect)]) {
        self.0.borrow_mut().toast_displays.push(displays.to_vec());
    }
    fn retain_split_handle_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        self.0
            .borrow_mut()
            .retained_interaction
            .push(spaces.clone());
    }
    fn set_cursor(&mut self, cursor: PointerCursor) {
        self.0.borrow_mut().cursors.push(cursor);
    }
}

fn fixture() -> (MacosPresentation, Rc<RefCell<Calls>>) {
    let calls = Rc::new(RefCell::new(Calls::default()));
    let recorder = Recorder(Rc::clone(&calls));
    (
        MacosPresentation::new(Box::new(recorder.clone()), Box::new(recorder)),
        calls,
    )
}

fn space(id: u64) -> SpaceId {
    SpaceId(id)
}

fn surface() -> BackdropSurface {
    BackdropSurface {
        key: BackdropSurfaceKey::Window(slat_core::LogicalWindowId(1)),
        state: BackdropState::Focused,
        rect: Rect::new(0.0, 0.0, 100.0, 100.0),
        corner_radius: 8.0,
    }
}

fn slot_placement() -> SlotDragHandlePlacement {
    SlotDragHandlePlacement {
        space_id: space(1),
        source_slot: 0,
        source_window: slat_core::LogicalWindowId(1),
        slot_rect: Rect::new(0.0, 0.0, 200.0, 200.0),
        handle_rect: Rect::new(80.0, -14.0, 48.0, 14.0),
        visible_rects: vec![Rect::new(80.0, -14.0, 48.0, 14.0)],
        revealed: true,
    }
}

fn split_placement() -> SplitHandlePlacement {
    SplitHandlePlacement {
        split_id: NodeId(2),
        left_child_index: 0,
        orientation: SplitOrientation::Horizontal,
        handle_rect: Rect::new(99.0, 0.0, 2.0, 200.0),
        parent_rect: Rect::new(0.0, 0.0, 200.0, 200.0),
        available_length: 200.0,
        state: SplitDividerState::Idle,
        seam_gap: 12.0,
        visible_rects: vec![Rect::new(99.0, 0.0, 2.0, 200.0)],
    }
}

fn anchor() -> ToastDisplayAnchor {
    ToastDisplayAnchor {
        display: DisplayId("display-1".into()),
        display_frame: Rect::new(0.0, 0.0, 1440.0, 900.0),
        visible_frame: Rect::new(0.0, 25.0, 1440.0, 850.0),
    }
}

#[test]
fn full_state_sync_is_idempotent_per_tick() {
    let (mut presentation, calls) = fixture();
    let s = space(1);
    for _ in 0..3 {
        presentation.sync_backdrop(Some(s), &[surface()]);
        presentation.sync_slot_drag_handle(s, Some(slot_placement()));
        presentation.sync_split_handles(s, &[split_placement()]);
        presentation.sync_toast_displays(&[anchor()]);
        presentation.set_cursor(PointerCursor::HorizontalResize);
    }
    {
        let calls = calls.borrow();
        assert_eq!(calls.backdrops.len(), 1, "same backdrop sync is a no-op");
        assert_eq!(calls.slot_handles.len(), 1);
        assert_eq!(calls.split_handles.len(), 1);
        assert_eq!(calls.toast_displays.len(), 1);
        assert_eq!(calls.cursors.len(), 1);
    }
    presentation.sync_backdrop(Some(s), &[]);
    assert_eq!(calls.borrow().backdrops.len(), 2, "a change forwards once");
}

#[test]
fn toast_presentation_is_edge_triggered_not_deduped() {
    let (mut presentation, calls) = fixture();
    let text = ApiToastText::success("TILING ON").with_detail("display 1");
    let frame = ToastFrame {
        display_frame: Rect::new(0.0, 0.0, 1440.0, 900.0),
        visible_frame: Rect::new(0.0, 25.0, 1440.0, 850.0),
    };
    let display = DisplayId("display-1".into());
    let spec = ToastSpec {
        duration_ms: 1200,
        fade_ms: 260,
        ..ToastSpec::default()
    };
    presentation.present_toast(&display, frame, &text, &spec);
    presentation.present_toast(&display, frame, &text, &spec);
    let calls = calls.borrow();
    assert_eq!(calls.toasts.len(), 2, "each call is a presentation edge");
    let (got_display, display_frame, visible_frame, domain_text, domain_spec) = &calls.toasts[0];
    assert_eq!(got_display, &display);
    assert_eq!(*display_frame, frame.display_frame);
    assert_eq!(*visible_frame, frame.visible_frame);
    assert_eq!(domain_text.layer_string(), "TILING ON\ndisplay 1");
    assert_eq!(domain_spec.duration_ms, 1200);
    assert_eq!(domain_spec.fade_ms, 260);
}

#[test]
fn toast_presentation_carries_the_full_configured_style() {
    use slat_platform_api::{
        ToastColor, ToastEasing, ToastPosition, ToastShadowSpec, ToastStrokeSpec,
    };
    let (mut presentation, calls) = fixture();
    let text = ApiToastText::info("3 / 4");
    let frame = ToastFrame {
        display_frame: Rect::new(0.0, 0.0, 1440.0, 900.0),
        visible_frame: Rect::new(0.0, 25.0, 1440.0, 850.0),
    };
    let display = DisplayId("display-1".into());
    let spec = ToastSpec {
        color: ToastColor::Label,
        background: ToastColor::Rgba(10, 20, 30, 0xCC),
        background_alpha: 0.5,
        corner_radius: 11.0,
        padding_x: 13.0,
        padding_y: 9.0,
        shadow: ToastShadowSpec {
            enabled: false,
            opacity: 0.2,
            radius: 6.0,
            offset_y: -3.0,
        },
        stroke: ToastStrokeSpec {
            color: ToastColor::Accent,
            width: 2.0,
        },
        duration_ms: 1400,
        fade_ms: 300,
        position: ToastPosition::BottomRight,
        top_inset: 14.0,
        edge_inset: 20.0,
        stack_gap: 4.0,
        font_size_ratio: 0.07,
        min_font_size: 18.0,
        line_height_ratio: 1.2,
        width_ratio: 0.55,
        easing: ToastEasing::Linear,
    };
    presentation.present_toast(&display, frame, &text, &spec);
    let calls = calls.borrow();
    let (_, _, _, _, got) = &calls.toasts[0];
    assert_eq!(got.duration_ms, 1400);
    assert_eq!(got.fade_ms, 300);
    assert_eq!(
        got.position,
        slat_platform_api::legacy::ToastPosition::BottomRight,
        "the configured anchor crosses the seam"
    );
    assert!(!got.shadow.enabled, "shadow = false crosses the seam");
    assert_eq!(got.shadow.opacity, 0.2);
    assert_eq!(got.shadow.radius, 6.0);
    assert_eq!(got.shadow.offset_y, -3.0);
    assert_eq!(got.stroke.width, 2.0);
    assert_eq!(
        got.stroke.color,
        slat_platform_api::legacy::BackdropColor::Semantic(
            slat_platform_api::legacy::PresentationColor::Accent
        ),
        "the configured stroke colour crosses the seam"
    );
    assert_eq!(
        got.color,
        slat_platform_api::legacy::BackdropColor::Semantic(
            slat_platform_api::legacy::PresentationColor::Label
        )
    );
    assert_eq!(
        got.background,
        slat_platform_api::legacy::BackdropColor::Rgba(10, 20, 30, 0xCC)
    );
    assert_eq!(got.background_alpha, 0.5);
    assert_eq!(got.corner_radius, 11.0);
    assert_eq!(got.padding_x, 13.0);
    assert_eq!(got.padding_y, 9.0);
    assert_eq!(got.top_inset, 14.0);
    assert_eq!(got.edge_inset, 20.0);
    assert_eq!(got.stack_gap, 4.0);
    assert_eq!(got.font_size_ratio, 0.07);
    assert_eq!(got.min_font_size, 18.0);
    assert_eq!(got.line_height_ratio, 1.2);
    assert_eq!(got.width_ratio, 0.55);
    assert_eq!(got.easing, slat_platform_api::legacy::ToastEasing::Linear);
}

#[test]
fn clear_interaction_lets_the_same_sync_reapply() {
    let (mut presentation, calls) = fixture();
    let s = space(1);
    presentation.sync_backdrop(Some(s), &[surface()]);
    presentation.sync_slot_drag_handle(s, Some(slot_placement()));
    presentation.clear_interaction();
    presentation.sync_backdrop(Some(s), &[surface()]);
    presentation.sync_slot_drag_handle(s, Some(slot_placement()));
    let calls = calls.borrow();
    assert_eq!(calls.cleared, 1);
    assert_eq!(calls.backdrops.len(), 2);
    assert_eq!(calls.slot_handles.len(), 2);
}

#[test]
fn retain_spaces_is_idempotent_and_drops_retired_space_state() {
    let (mut presentation, calls) = fixture();
    let kept = space(1);
    let retired = space(2);
    presentation.sync_backdrop(Some(kept), &[surface()]);
    presentation.sync_backdrop(Some(retired), &[surface()]);
    presentation.sync_split_handles(kept, &[split_placement()]);
    presentation.sync_split_handles(retired, &[split_placement()]);
    let spaces = BTreeSet::from([kept]);
    presentation.retain_spaces(&spaces);
    presentation.retain_spaces(&spaces);
    assert_eq!(calls.borrow().retained_backdrop.len(), 1);
    assert_eq!(calls.borrow().retained_interaction.len(), 1);
    // The retired Space's cached state is gone: a fresh sync re-forwards.
    presentation.sync_split_handles(retired, &[split_placement()]);
    assert_eq!(calls.borrow().split_handles.len(), 3);
}

#[test]
fn standin_controls_switch_is_configuration_only() {
    let (mut presentation, _calls) = fixture();
    assert!(presentation.standin_controls_enabled());
    presentation.set_standin_controls_enabled(false);
    assert!(!presentation.standin_controls_enabled());
    presentation.set_standin_controls_enabled(true);
    assert!(presentation.standin_controls_enabled());
}
