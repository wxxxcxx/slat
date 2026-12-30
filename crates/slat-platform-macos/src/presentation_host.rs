//! Full-state presentation sync over the implementation package's existing
//! Underlay / Floating Overlay ports.
//!
//! `Presentation` is declarative: the daemon hands the full current state
//! every tick and this host diffs it internally, forwarding only changes. The
//! caches live here, never in the daemon. Toast presentation is the one
//! edge-triggered intent and is forwarded once per call.

use slat_core::{DisplayId, SpaceId, WindowId};
use slat_domain::{
    BackdropPresenting, InteractionPresenting, StandInContent, StandInControlsPresentationSpec,
    StandInPresentationSpec, StandInPresenter, StandInResidentChromeSpec, ToastLevel,
    ToastPresentationSpec, ToastText,
};
use slat_platform_api::{
    BackdropSurface, PlatformWindow, PointerCursor, Presentation, SlotDragHandlePlacement,
    SplitHandlePlacement, ToastColor, ToastDisplayAnchor, ToastEasing, ToastFrame, ToastPosition,
    ToastSpec,
};
use std::collections::{BTreeMap, BTreeSet};

pub struct MacosPresentation {
    backdrop: Box<dyn BackdropPresenting>,
    interaction: Box<dyn InteractionPresenting>,
    backdrops: BTreeMap<Option<SpaceId>, Vec<BackdropSurface>>,
    slot_handles: BTreeMap<SpaceId, Option<SlotDragHandlePlacement>>,
    split_handles: BTreeMap<SpaceId, Vec<SplitHandlePlacement>>,
    toast_displays: Vec<ToastDisplayAnchor>,
    cursor: Option<PointerCursor>,
    retained_spaces: Option<BTreeSet<SpaceId>>,
    standin_controls_enabled: bool,
    standin_controls_configured: bool,
}

impl MacosPresentation {
    pub fn new(
        backdrop: Box<dyn BackdropPresenting>,
        interaction: Box<dyn InteractionPresenting>,
    ) -> Self {
        Self {
            backdrop,
            interaction,
            backdrops: BTreeMap::new(),
            slot_handles: BTreeMap::new(),
            split_handles: BTreeMap::new(),
            toast_displays: Vec::new(),
            cursor: None,
            retained_spaces: None,
            standin_controls_enabled: true,
            standin_controls_configured: false,
        }
    }

    pub const fn standin_controls_enabled(&self) -> bool {
        self.standin_controls_enabled
    }
}

fn domain_text(text: &slat_platform_api::ToastText) -> ToastText {
    let level = match text.level {
        slat_platform_api::ToastLevel::Info => ToastLevel::Info,
        slat_platform_api::ToastLevel::Success => ToastLevel::Success,
        slat_platform_api::ToastLevel::Warning => ToastLevel::Warning,
        slat_platform_api::ToastLevel::Error => ToastLevel::Error,
    };
    ToastText {
        primary: text.primary.clone(),
        secondary: text.secondary.clone(),
        level,
        duration_ms: text.duration_ms,
    }
}

fn domain_color(color: ToastColor) -> slat_domain::BackdropColor {
    use slat_domain::{BackdropColor, PresentationColor};
    match color {
        ToastColor::None => BackdropColor::None,
        ToastColor::White => BackdropColor::Semantic(PresentationColor::White),
        ToastColor::Label => BackdropColor::Semantic(PresentationColor::Label),
        ToastColor::Accent => BackdropColor::Semantic(PresentationColor::Accent),
        ToastColor::Rgba(r, g, b, a) => BackdropColor::Rgba(r, g, b, a),
    }
}

/// The complete implementation-side spec for one Toast: every semantic
/// paint value the daemon sent crosses unchanged, with no defaulted fields.
fn domain_spec(spec: &ToastSpec) -> ToastPresentationSpec {
    use slat_domain::{ToastEasing as DomainEasing, ToastPosition as DomainPosition};
    let position = match spec.position {
        ToastPosition::TopLeft => DomainPosition::TopLeft,
        ToastPosition::TopCenter => DomainPosition::TopCenter,
        ToastPosition::TopRight => DomainPosition::TopRight,
        ToastPosition::Center => DomainPosition::Center,
        ToastPosition::BottomLeft => DomainPosition::BottomLeft,
        ToastPosition::BottomCenter => DomainPosition::BottomCenter,
        ToastPosition::BottomRight => DomainPosition::BottomRight,
    };
    let easing = match spec.easing {
        ToastEasing::Linear => DomainEasing::Linear,
        ToastEasing::EaseOut => DomainEasing::EaseOut,
    };
    ToastPresentationSpec {
        color: domain_color(spec.color),
        background: domain_color(spec.background),
        background_alpha: spec.background_alpha,
        corner_radius: spec.corner_radius,
        padding_x: spec.padding_x,
        padding_y: spec.padding_y,
        shadow: slat_domain::ToastShadowSpec {
            enabled: spec.shadow.enabled,
            opacity: spec.shadow.opacity,
            radius: spec.shadow.radius,
            offset_y: spec.shadow.offset_y,
        },
        stroke: slat_domain::ToastStrokeSpec {
            color: domain_color(spec.stroke.color),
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

impl Presentation for MacosPresentation {
    fn sync_backdrop(&mut self, space: Option<SpaceId>, surfaces: &[BackdropSurface]) {
        if self
            .backdrops
            .get(&space)
            .is_some_and(|cached| cached == surfaces)
        {
            return;
        }
        self.backdrops.insert(space, surfaces.to_vec());
        self.backdrop.present(space, surfaces);
    }

    fn sync_slot_drag_handle(
        &mut self,
        space: SpaceId,
        placement: Option<SlotDragHandlePlacement>,
    ) {
        if self.slot_handles.get(&space) == Some(&placement) {
            return;
        }
        self.slot_handles.insert(space, placement.clone());
        self.interaction
            .update_slot_drag_handle_for_space(space, placement);
    }

    fn sync_split_handles(&mut self, space: SpaceId, placements: &[SplitHandlePlacement]) {
        if self
            .split_handles
            .get(&space)
            .is_some_and(|cached| cached == placements)
        {
            return;
        }
        self.split_handles.insert(space, placements.to_vec());
        self.interaction
            .update_split_handles_for_space(space, placements);
    }

    fn sync_toast_displays(&mut self, displays: &[ToastDisplayAnchor]) {
        if self.toast_displays == displays {
            return;
        }
        self.toast_displays = displays.to_vec();
        let anchors: Vec<(DisplayId, slat_core::Rect)> = displays
            .iter()
            .map(|anchor| (anchor.display.clone(), anchor.display_frame))
            .collect();
        self.interaction.sync_toast_displays(&anchors);
    }

    fn clear_interaction(&mut self) {
        self.backdrops.clear();
        self.slot_handles.clear();
        self.split_handles.clear();
        self.interaction.clear_interaction_presentation();
    }

    fn retain_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        if self.retained_spaces.as_ref() == Some(spaces) {
            return;
        }
        self.retained_spaces = Some(spaces.clone());
        self.backdrops.retain(|key, _| match key {
            Some(space) => spaces.contains(space),
            None => false,
        });
        self.slot_handles.retain(|space, _| spaces.contains(space));
        self.split_handles.retain(|space, _| spaces.contains(space));
        self.interaction.retain_split_handle_spaces(spaces);
        self.backdrop.retain_spaces(spaces);
    }

    fn set_cursor(&mut self, cursor: PointerCursor) {
        if self.cursor == Some(cursor) {
            return;
        }
        self.cursor = Some(cursor);
        self.interaction.set_cursor(cursor);
    }

    fn present_toast(
        &mut self,
        display: &DisplayId,
        frame: ToastFrame,
        text: &slat_platform_api::ToastText,
        spec: &ToastSpec,
    ) {
        // Edge-triggered: no dedupe cache; one call, one presentation.
        let domain_text = domain_text(text);
        let domain_spec = domain_spec(spec);
        self.interaction.present_toast(
            display,
            frame.display_frame,
            frame.visible_frame,
            &domain_text,
            &domain_spec,
        );
    }

    fn set_standin_controls_enabled(&mut self, enabled: bool) {
        if self.standin_controls_configured && self.standin_controls_enabled == enabled {
            return;
        }
        self.standin_controls_configured = true;
        self.standin_controls_enabled = enabled;
    }
}

/// Presentation-side adapter that gives `MacosPlatform` a stand-in carrier
/// without making the primitive module depend on presentation types.
pub(crate) struct StandInProxyCarrier {
    presenter: crate::SystemStandInPresenter,
}

impl StandInProxyCarrier {
    pub(crate) fn new() -> Result<Self, String> {
        let presenter = crate::SystemStandInPresenter::new(
            crate::SystemDesktop::new(),
            StandInPresentationSpec::default(),
            StandInControlsPresentationSpec::default(),
            StandInResidentChromeSpec::default(),
        )?;
        Ok(Self { presenter })
    }

    fn logical(window: PlatformWindow) -> Option<slat_domain::LogicalWindowId> {
        u32::try_from(window.raw())
            .ok()
            .map(WindowId)
            .map(crate::identity_bridge::legacy_surface_to_logical)
    }
}

impl crate::platform::ProxyCarrier for StandInProxyCarrier {
    fn present_proxy(
        &mut self,
        window: PlatformWindow,
        frame: slat_core::Rect,
        already_presented: bool,
    ) -> bool {
        let Some(logical) = Self::logical(window) else {
            return false;
        };
        if already_presented {
            self.presenter.set_stand_in_frame(logical, frame)
        } else {
            StandInPresenter::present(
                &mut self.presenter,
                logical,
                frame,
                StandInContent::Snapshot(None),
            );
            true
        }
    }

    fn dismiss_proxy(&mut self, window: PlatformWindow) {
        if let Some(logical) = Self::logical(window) {
            StandInPresenter::dismiss(&mut self.presenter, logical);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MacosPresentation;
    use slat_core::{DisplayId, NodeId, Rect, SpaceId, SplitOrientation};
    use slat_domain::{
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
        let (got_display, display_frame, visible_frame, domain_text, domain_spec) =
            &calls.toasts[0];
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
            slat_domain::ToastPosition::BottomRight,
            "the configured anchor crosses the seam"
        );
        assert!(!got.shadow.enabled, "shadow = false crosses the seam");
        assert_eq!(got.shadow.opacity, 0.2);
        assert_eq!(got.shadow.radius, 6.0);
        assert_eq!(got.shadow.offset_y, -3.0);
        assert_eq!(got.stroke.width, 2.0);
        assert_eq!(
            got.stroke.color,
            slat_domain::BackdropColor::Semantic(slat_domain::PresentationColor::Accent),
            "the configured stroke colour crosses the seam"
        );
        assert_eq!(
            got.color,
            slat_domain::BackdropColor::Semantic(slat_domain::PresentationColor::Label)
        );
        assert_eq!(
            got.background,
            slat_domain::BackdropColor::Rgba(10, 20, 30, 0xCC)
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
        assert_eq!(got.easing, slat_domain::ToastEasing::Linear);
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
}
