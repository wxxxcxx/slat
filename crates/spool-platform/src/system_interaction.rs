//! AppKit drag target and split-handle overlays. All Apple objects stay here.

use objc2::{
    AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::{Allocated, Retained},
};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSCursor, NSEvent, NSPanel, NSTrackingArea, NSTrackingAreaOptions,
    NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use spool_domain::{
    DragSwapPlacement, InteractionPresentationSpec, InteractionPresenting, NodeId, PointerCursor,
    PresentationCollectionBehavior, PresentationColor, PresentationWindowLevel, Rect,
    SlotDragFeedback, SlotDragFeedbackKind, SlotDragHandlePlacement, SpaceId, SplitHandlePlacement,
    WindowId, needs_placement,
};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HandleCursor {
    HorizontalResize,
    VerticalResize,
    OpenHand,
}

struct FirstMouseInteractionViewIvars {
    cursor: Cell<HandleCursor>,
}

define_class!(
    // SAFETY: NSView supports subclassing; this view stores only a Copy cursor kind.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = FirstMouseInteractionViewIvars]
    struct FirstMouseInteractionView;

    impl FirstMouseInteractionView {
        #[unsafe(method_id(initWithFrame:cursorKind:))]
        fn init_with_frame_cursor_kind(
            this: Allocated<Self>,
            frame: NSRect,
            cursor_kind: isize,
        ) -> Retained<Self> {
            let cursor = match cursor_kind {
                0 => HandleCursor::HorizontalResize,
                1 => HandleCursor::VerticalResize,
                _ => HandleCursor::OpenHand,
            };
            let this = this.set_ivars(FirstMouseInteractionViewIvars {
                cursor: Cell::new(cursor),
            });
            unsafe { msg_send![super(this), initWithFrame: frame] }
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[allow(deprecated)]
        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            unsafe { msg_send![super(self), resetCursorRects] }
            let cursor = match self.ivars().cursor.get() {
                HandleCursor::HorizontalResize => NSCursor::resizeLeftRightCursor(),
                HandleCursor::VerticalResize => NSCursor::resizeUpDownCursor(),
                HandleCursor::OpenHand => NSCursor::openHandCursor(),
            };
            self.addCursorRect_cursor(self.bounds(), &cursor);
        }
    }
);

impl FirstMouseInteractionView {
    fn with_frame(frame: NSRect, cursor: HandleCursor) -> Retained<Self> {
        let view: Allocated<Self> = unsafe { msg_send![Self::class(), alloc] };
        let cursor_kind = match cursor {
            HandleCursor::HorizontalResize => 0_isize,
            HandleCursor::VerticalResize => 1_isize,
            HandleCursor::OpenHand => 2_isize,
        };
        unsafe { msg_send![view, initWithFrame: frame, cursorKind: cursor_kind] }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct InteractionWindowAttributes {
    pub window_number: isize,
    pub frame: Rect,
    pub level: isize,
    pub ignores_mouse_events: bool,
    pub is_visible: bool,
    pub is_key_window: bool,
    pub is_main_window: bool,
    pub content_bounds: Rect,
    pub tracking_area_rects: Vec<Rect>,
    pub windowserver_is_onscreen: Option<bool>,
    pub nonactivating_panel: bool,
    pub accepts_first_mouse: bool,
    pub transient: bool,
    pub can_join_all_spaces: bool,
    pub ignores_cycle: bool,
}

impl InteractionWindowAttributes {
    pub fn tracking_area_count(&self) -> usize {
        self.tracking_area_rects.len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct HandleKey {
    space_id: SpaceId,
    split_id: NodeId,
    left_child_index: usize,
}

struct SplitHandleWindow {
    window: Retained<NSPanel>,
    content: Retained<FirstMouseInteractionView>,
    pill: Retained<NSView>,
    tracking: Option<Retained<NSTrackingArea>>,
    placed_rect: Option<Rect>,
}

struct SlotDragHandleWindow {
    window: Retained<NSPanel>,
    content: Retained<FirstMouseInteractionView>,
    pill: Retained<NSView>,
    tracking: Option<Retained<NSTrackingArea>>,
    placement: SlotDragHandlePlacement,
}

struct SlotDragFeedbackWindow {
    window: Retained<NSWindow>,
    content: Retained<NSView>,
    kind: SlotDragFeedbackKind,
}

/// Production overlays for Slot Drag, the legacy drag preview, and every
/// split-handle gap.
pub struct SystemInteraction {
    marker: MainThreadMarker,
    drag_window: Retained<NSWindow>,
    drag_frame: Retained<NSView>,
    drag_aura: Retained<objc2_app_kit::NSView>,
    drag_placed: Option<DragSwapPlacement>,
    handles: BTreeMap<HandleKey, SplitHandleWindow>,
    slot_drag_handle: Option<SlotDragHandleWindow>,
    slot_drag_feedback: Vec<SlotDragFeedbackWindow>,
    cursor: PointerCursor,
    presentation: InteractionPresentationSpec,
}

impl SystemInteraction {
    pub fn new(presentation: InteractionPresentationSpec) -> Result<Self, String> {
        let marker = MainThreadMarker::new().ok_or_else(|| {
            "interaction overlays must be created on the AppKit main thread".to_string()
        })?;
        let drag_window = borderless_window(
            marker,
            true,
            super::presentation::window_level(presentation.window_level),
        );
        drag_window.setCollectionBehavior(super::presentation::behavior(
            presentation.collection_behavior,
        ));
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
        let drag_frame = NSView::initWithFrame(NSView::alloc(marker), frame);
        drag_frame.setWantsLayer(true);
        if let Some(layer) = drag_frame.layer() {
            layer.setCornerRadius(presentation.corner_radius);
            layer.setMasksToBounds(true);
            layer.setBorderWidth(presentation.border_width);
            let accent = super::presentation::color(presentation.accent_color);
            layer.setBorderColor(Some(&accent.CGColor()));
            layer.setBackgroundColor(Some(&NSColor::clearColor().CGColor()));
        }
        let drag_aura =
            objc2_app_kit::NSView::initWithFrame(objc2_app_kit::NSView::alloc(marker), frame);
        drag_aura.setWantsLayer(true);
        if let Some(layer) = drag_aura.layer() {
            layer.setCornerRadius(presentation.swap_drop_zone_corner_radius);
            layer.setMasksToBounds(true);
            layer.setBorderWidth(presentation.border_width);
            let accent = super::presentation::color(presentation.accent_color);
            layer.setBorderColor(Some(&accent.CGColor()));
            layer.setBackgroundColor(Some(
                &accent
                    .colorWithAlphaComponent(presentation.swap_drop_zone_fill_alpha)
                    .CGColor(),
            ));
        }
        drag_frame.addSubview(&drag_aura);
        drag_window.setContentView(Some(&drag_frame));

        Ok(Self {
            marker,
            drag_window,
            drag_frame,
            drag_aura,
            drag_placed: None,
            handles: BTreeMap::new(),
            slot_drag_handle: None,
            slot_drag_feedback: Vec::new(),
            cursor: PointerCursor::Arrow,
            presentation,
        })
    }

    pub fn drag_overlay_attributes(&self) -> InteractionWindowAttributes {
        window_attributes(&self.drag_window, None)
    }

    pub fn drag_drop_zone_fill_alpha(&self) -> Option<f64> {
        let color = self.drag_aura.layer()?.backgroundColor()?;
        Some(objc2_core_graphics::CGColor::alpha(Some(&color)))
    }

    pub fn drag_target_frame_fill_alpha(&self) -> Option<f64> {
        let color = self.drag_frame.layer()?.backgroundColor()?;
        Some(objc2_core_graphics::CGColor::alpha(Some(&color)))
    }

    pub fn drag_drop_zone_frame(&self) -> Option<Rect> {
        let target = self.drag_placed?;
        let local = self.drag_aura.frame();
        Some(Rect::new(
            target.target_rect.origin.x + local.origin.x,
            target.target_rect.origin.y + target.target_rect.size.height
                - local.origin.y
                - local.size.height,
            local.size.width,
            local.size.height,
        ))
    }

    pub fn split_handle_attributes(&self) -> Vec<InteractionWindowAttributes> {
        self.handles
            .values()
            .map(|handle| window_attributes(&handle.window, handle.tracking.as_ref()))
            .collect()
    }

    pub fn slot_drag_handle_attributes(&self) -> Option<InteractionWindowAttributes> {
        self.slot_drag_handle
            .as_ref()
            .map(|handle| window_attributes(&handle.window, handle.tracking.as_ref()))
    }

    pub fn slot_drag_feedback_attributes(&self) -> Vec<InteractionWindowAttributes> {
        self.slot_drag_feedback
            .iter()
            .filter(|feedback| feedback.window.isVisible())
            .map(|feedback| window_attributes(&feedback.window, None))
            .collect()
    }

    pub fn slot_drag_target_attributes(&self) -> Option<InteractionWindowAttributes> {
        self.slot_drag_feedback
            .iter()
            .find(|feedback| feedback.kind != SlotDragFeedbackKind::Source)
            .filter(|feedback| feedback.window.isVisible())
            .map(|feedback| window_attributes(&feedback.window, None))
    }

    pub const fn current_cursor(&self) -> PointerCursor {
        self.cursor
    }
}

impl InteractionPresenting for SystemInteraction {
    fn present_drag_target(&mut self, target: Option<DragSwapPlacement>) {
        let Some(target) = target else {
            self.drag_window.orderOut(None);
            return;
        };
        if !needs_placement(
            self.drag_placed.map(|placed| placed.target_rect),
            self.drag_window.isVisible(),
            target.target_rect,
        ) && self.drag_placed == Some(target)
        {
            return;
        }
        self.drag_placed = Some(target);
        let frame = engine_rect_to_appkit(target.target_rect);
        self.drag_window.setFrame_display(frame, true);
        self.drag_frame
            .setFrame(NSRect::new(NSPoint::new(0.0, 0.0), frame.size));
        let drop_local = Rect::new(
            target.drop_zone.origin.x - target.target_rect.origin.x,
            target.target_rect.size.height
                - (target.drop_zone.origin.y - target.target_rect.origin.y)
                - target.drop_zone.size.height,
            target.drop_zone.size.width,
            target.drop_zone.size.height,
        );
        self.drag_aura.setFrame(NSRect::new(
            NSPoint::new(drop_local.origin.x, drop_local.origin.y),
            NSSize::new(drop_local.size.width, drop_local.size.height),
        ));
        if let Some(layer) = self.drag_aura.layer() {
            let accent = super::presentation::color(self.presentation.accent_color);
            let alpha = if target.drop_active {
                self.presentation.swap_drop_zone_active_fill_alpha
            } else {
                self.presentation.swap_drop_zone_fill_alpha
            };
            layer.setBackgroundColor(Some(&accent.colorWithAlphaComponent(alpha).CGColor()));
        }
        self.drag_window.orderFrontRegardless();
    }

    fn update_slot_drag_handle(&mut self, placement: Option<SlotDragHandlePlacement>) {
        let Some(placement) = placement else {
            if let Some(handle) = self.slot_drag_handle.take() {
                handle.window.orderOut(None);
            }
            return;
        };
        if self
            .slot_drag_handle
            .as_ref()
            .is_some_and(|handle| handle.placement == placement && handle.window.isVisible())
        {
            return;
        }
        if self.slot_drag_handle.is_none() {
            self.slot_drag_handle = Some(SlotDragHandleWindow::new(
                self.marker,
                &placement,
                self.presentation,
            ));
        }
        let handle = self
            .slot_drag_handle
            .as_mut()
            .expect("the Slot Drag Handle was created above");
        handle.placement = placement.clone();
        let frame = engine_rect_to_appkit(placement.handle_rect);
        handle.window.setFrame_display(frame, true);
        let bounds = NSRect::new(NSPoint::new(0.0, 0.0), frame.size);
        handle.content.setFrame(bounds);
        handle.pill.setFrame(bounds);
        handle.update_tracking_area(bounds);
        handle.window.orderFrontRegardless();
    }

    fn present_slot_drag_feedback(&mut self, feedback: &[SlotDragFeedback]) {
        if feedback.is_empty() {
            for window in &self.slot_drag_feedback {
                window.window.orderOut(None);
            }
            self.slot_drag_feedback.clear();
            return;
        }
        while self.slot_drag_feedback.len() < feedback.len() {
            let kind = feedback[self.slot_drag_feedback.len()].kind;
            self.slot_drag_feedback.push(SlotDragFeedbackWindow::new(
                self.marker,
                kind,
                self.presentation,
            ));
        }
        for (window, feedback) in self.slot_drag_feedback.iter_mut().zip(feedback) {
            window.present(*feedback, self.presentation);
        }
        for window in self.slot_drag_feedback.iter().skip(feedback.len()) {
            window.window.orderOut(None);
        }
    }

    fn update_split_handles(&mut self, placements: &[SplitHandlePlacement]) {
        self.update_split_handles_for_space(SpaceId(0), placements);
    }

    fn update_split_handles_for_space(
        &mut self,
        space_id: SpaceId,
        placements: &[SplitHandlePlacement],
    ) {
        let active: BTreeSet<_> = placements
            .iter()
            .map(|placement| HandleKey {
                space_id,
                split_id: placement.split_id,
                left_child_index: placement.left_child_index,
            })
            .collect();
        // Refresh only this Space's surfaces. Other visible Spaces keep their
        // handles until the caller supplies the complete visible-Space set.
        for (key, handle) in &self.handles {
            if key.space_id == space_id {
                handle.window.orderOut(None);
            }
        }
        for placement in placements {
            let key = HandleKey {
                space_id,
                split_id: placement.split_id,
                left_child_index: placement.left_child_index,
            };
            let handle = self.handles.entry(key).or_insert_with(|| {
                SplitHandleWindow::new(self.marker, placement, self.presentation)
            });
            handle.placed_rect = Some(placement.gap_rect);
            let frame = engine_rect_to_appkit(placement.gap_rect);
            handle.window.setFrame_display(frame, true);
            handle
                .content
                .setFrame(NSRect::new(NSPoint::new(0.0, 0.0), frame.size));
            handle
                .window
                .invalidateCursorRectsForView(&handle.content.clone());
            let bounds = handle.content.bounds();
            handle.update_tracking_area(bounds);
            let presentation = self.presentation;
            let pill_frame = match placement.orientation {
                spool_domain::SplitOrientation::Horizontal => NSRect::new(
                    NSPoint::new(
                        (bounds.size.width - presentation.handle_thumb_thickness) / 2.0,
                        (bounds.size.height
                            - bounds.size.height.min(presentation.handle_thumb_max_length)
                                * presentation.handle_thumb_fraction)
                            / 2.0,
                    ),
                    NSSize::new(
                        presentation.handle_thumb_thickness,
                        bounds.size.height.min(presentation.handle_thumb_max_length)
                            * presentation.handle_thumb_fraction,
                    ),
                ),
                spool_domain::SplitOrientation::Vertical => NSRect::new(
                    NSPoint::new(
                        (bounds.size.width
                            - bounds.size.width.min(presentation.handle_thumb_max_length))
                            / 2.0,
                        (bounds.size.height - presentation.handle_thumb_thickness) / 2.0,
                    ),
                    NSSize::new(
                        bounds.size.width.min(presentation.handle_thumb_max_length)
                            * presentation.handle_thumb_fraction,
                        presentation.handle_thumb_thickness,
                    ),
                ),
            };
            handle.pill.setFrame(pill_frame);
            handle.window.orderFrontRegardless();
        }
        let unused: Vec<_> = self
            .handles
            .keys()
            .filter(|key| key.space_id == space_id && !active.contains(key))
            .copied()
            .collect();
        for key in unused {
            if let Some(handle) = self.handles.remove(&key) {
                handle.window.orderOut(None);
            }
        }
    }

    fn retain_split_handle_spaces(&mut self, visible_spaces: &BTreeSet<SpaceId>) {
        for (key, handle) in &self.handles {
            if !visible_spaces.contains(&key.space_id) {
                handle.window.orderOut(None);
            }
        }
        if self
            .slot_drag_handle
            .as_ref()
            .is_some_and(|handle| !visible_spaces.contains(&handle.placement.space_id))
            && let Some(handle) = self.slot_drag_handle.as_ref()
        {
            handle.window.orderOut(None);
        }
    }

    fn set_cursor(&mut self, cursor: PointerCursor) {
        self.cursor = cursor;
        #[allow(deprecated)]
        match cursor {
            PointerCursor::Arrow => NSCursor::arrowCursor().set(),
            PointerCursor::OpenHand => NSCursor::openHandCursor().set(),
            PointerCursor::ClosedHand => NSCursor::closedHandCursor().set(),
            PointerCursor::HorizontalResize => NSCursor::resizeLeftRightCursor().set(),
            PointerCursor::VerticalResize => NSCursor::resizeUpDownCursor().set(),
        }
    }
}

impl SplitHandleWindow {
    fn update_tracking_area(&mut self, rect: NSRect) {
        if let Some(tracking) = self.tracking.take() {
            self.content.removeTrackingArea(&tracking);
        }
        let tracking = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                rect,
                tracking_options(),
                Some(&self.content),
                None,
            )
        };
        self.content.addTrackingArea(&tracking);
        self.tracking = Some(tracking);
    }

    fn new(
        marker: MainThreadMarker,
        placement: &SplitHandlePlacement,
        presentation: InteractionPresentationSpec,
    ) -> Self {
        let window = borderless_panel(
            marker,
            super::presentation::window_level(presentation.handle_window_level),
        );
        window.setCollectionBehavior(super::presentation::behavior(
            presentation.collection_behavior,
        ));
        window.setAcceptsMouseMovedEvents(true);
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
        let content = FirstMouseInteractionView::with_frame(
            frame,
            match placement.orientation {
                spool_domain::SplitOrientation::Horizontal => HandleCursor::HorizontalResize,
                spool_domain::SplitOrientation::Vertical => HandleCursor::VerticalResize,
            },
        );
        content.setWantsLayer(true);
        let pill = NSView::initWithFrame(NSView::alloc(marker), frame);
        pill.setWantsLayer(true);
        if let Some(layer) = pill.layer() {
            layer.setBackgroundColor(Some(
                &super::presentation::color(spool_domain::PresentationColor::Label)
                    .colorWithAlphaComponent(presentation.handle_thumb_alpha)
                    .CGColor(),
            ));
            layer.setCornerRadius(presentation.handle_corner_radius);
            layer.setMasksToBounds(true);
        }
        content.addSubview(&pill);
        let tracking = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                frame,
                tracking_options(),
                Some(&content),
                None,
            )
        };
        content.addTrackingArea(&tracking);
        window.setContentView(Some(&content));
        let _ = placement;
        Self {
            window,
            content,
            pill,
            tracking: Some(tracking),
            placed_rect: None,
        }
    }
}

impl SlotDragHandleWindow {
    fn update_tracking_area(&mut self, rect: NSRect) {
        if let Some(tracking) = self.tracking.take() {
            self.content.removeTrackingArea(&tracking);
        }
        let tracking = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                rect,
                tracking_options(),
                Some(&self.content),
                None,
            )
        };
        self.content.addTrackingArea(&tracking);
        self.tracking = Some(tracking);
    }

    fn new(
        marker: MainThreadMarker,
        placement: &SlotDragHandlePlacement,
        presentation: InteractionPresentationSpec,
    ) -> Self {
        let spec = presentation.slot_drag_handle;
        let window = borderless_panel(marker, super::presentation::window_level(spec.window_level));
        window.setCollectionBehavior(super::presentation::behavior(spec.collection_behavior));
        window.setAcceptsMouseMovedEvents(true);
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
        let content = FirstMouseInteractionView::with_frame(frame, HandleCursor::OpenHand);
        content.setWantsLayer(true);
        let pill = NSView::initWithFrame(NSView::alloc(marker), frame);
        pill.setWantsLayer(true);
        if let Some(layer) = pill.layer() {
            layer.setBackgroundColor(Some(
                &super::presentation::color(spec.fill_color)
                    .colorWithAlphaComponent(spec.fill_alpha)
                    .CGColor(),
            ));
            layer.setCornerRadius(spec.corner_radius);
            layer.setMasksToBounds(true);
        }
        content.addSubview(&pill);
        let tracking = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                frame,
                tracking_options(),
                Some(&content),
                None,
            )
        };
        content.addTrackingArea(&tracking);
        window.setContentView(Some(&content));
        Self {
            window,
            content,
            pill,
            tracking: Some(tracking),
            placement: placement.clone(),
        }
    }
}

struct SlotDragFeedbackStyle {
    border_color: PresentationColor,
    border_width: f64,
    border_alpha: f64,
    corner_radius: f64,
    window_level: PresentationWindowLevel,
    collection_behavior: PresentationCollectionBehavior,
}

impl SlotDragFeedbackWindow {
    fn new(
        marker: MainThreadMarker,
        kind: SlotDragFeedbackKind,
        presentation: InteractionPresentationSpec,
    ) -> Self {
        let style = slot_drag_feedback_style(presentation, kind);
        let window = borderless_window(
            marker,
            true,
            super::presentation::window_level(style.window_level),
        );
        window.setCollectionBehavior(super::presentation::behavior(style.collection_behavior));
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
        let content = NSView::initWithFrame(NSView::alloc(marker), frame);
        content.setWantsLayer(true);
        window.setContentView(Some(&content));
        Self {
            window,
            content,
            kind,
        }
    }

    fn present(&mut self, feedback: SlotDragFeedback, presentation: InteractionPresentationSpec) {
        let style = slot_drag_feedback_style(presentation, feedback.kind);
        self.kind = feedback.kind;
        self.window
            .setLevel(super::presentation::window_level(style.window_level));
        self.window
            .setCollectionBehavior(super::presentation::behavior(style.collection_behavior));
        let frame = engine_rect_to_appkit(feedback.rect);
        self.window.setFrame_display(frame, true);
        self.content
            .setFrame(NSRect::new(NSPoint::new(0.0, 0.0), frame.size));
        if let Some(layer) = self.content.layer() {
            layer.setCornerRadius(style.corner_radius);
            layer.setMasksToBounds(true);
            layer.setBorderWidth(style.border_width);
            let color = super::presentation::color(style.border_color)
                .colorWithAlphaComponent(style.border_alpha);
            layer.setBorderColor(Some(&color.CGColor()));
            layer.setBackgroundColor(Some(&NSColor::clearColor().CGColor()));
        }
        self.window.orderFrontRegardless();
    }
}

fn slot_drag_feedback_style(
    presentation: InteractionPresentationSpec,
    kind: SlotDragFeedbackKind,
) -> SlotDragFeedbackStyle {
    match kind {
        SlotDragFeedbackKind::Source => {
            let source = presentation.slot_drag_source;
            SlotDragFeedbackStyle {
                border_color: source.border_color,
                border_width: source.border_width,
                border_alpha: source.border_alpha,
                corner_radius: source.corner_radius,
                window_level: source.window_level,
                collection_behavior: source.collection_behavior,
            }
        }
        SlotDragFeedbackKind::Target => {
            let target = presentation.slot_drag_target;
            SlotDragFeedbackStyle {
                border_color: target.border_color,
                border_width: target.border_width,
                border_alpha: target.border_alpha,
                corner_radius: target.corner_radius,
                window_level: target.window_level,
                collection_behavior: target.collection_behavior,
            }
        }
        SlotDragFeedbackKind::ActiveTarget => {
            let target = presentation.slot_drag_target;
            SlotDragFeedbackStyle {
                border_color: target.active_border_color,
                border_width: target.active_border_width,
                border_alpha: target.active_border_alpha,
                corner_radius: target.corner_radius,
                window_level: target.window_level,
                collection_behavior: target.collection_behavior,
            }
        }
    }
}

fn tracking_options() -> NSTrackingAreaOptions {
    NSTrackingAreaOptions::MouseEnteredAndExited
        | NSTrackingAreaOptions::MouseMoved
        | NSTrackingAreaOptions::CursorUpdate
        | NSTrackingAreaOptions::ActiveAlways
        | NSTrackingAreaOptions::EnabledDuringMouseDrag
}

fn borderless_panel(
    marker: MainThreadMarker,
    level: objc2_app_kit::NSWindowLevel,
) -> Retained<NSPanel> {
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(marker),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0)),
        NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
        NSBackingStoreType::Buffered,
        false,
    );
    panel.setFloatingPanel(true);
    panel.setBecomesKeyOnlyIfNeeded(true);
    panel.setWorksWhenModal(true);
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(false);
    panel.setIgnoresMouseEvents(false);
    panel.setLevel(level);
    panel
}

fn borderless_window(
    marker: MainThreadMarker,
    ignores_mouse_events: bool,
    level: objc2_app_kit::NSWindowLevel,
) -> Retained<NSWindow> {
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(marker),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0)),
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(false);
    window.setIgnoresMouseEvents(ignores_mouse_events);
    window.setLevel(level);
    window
}

fn window_attributes(
    window: &NSWindow,
    tracking: Option<&Retained<NSTrackingArea>>,
) -> InteractionWindowAttributes {
    let content_bounds = window.contentView().map_or_else(
        || Rect::new(0.0, 0.0, 0.0, 0.0),
        |content| {
            let bounds = content.bounds();
            Rect::new(
                bounds.origin.x,
                bounds.origin.y,
                bounds.size.width,
                bounds.size.height,
            )
        },
    );
    let window_number = window.windowNumber();
    InteractionWindowAttributes {
        window_number,
        frame: appkit_rect_to_engine(window.frame()),
        level: window.level(),
        ignores_mouse_events: window.ignoresMouseEvents(),
        is_visible: window.isVisible(),
        is_key_window: window.isKeyWindow(),
        is_main_window: window.isMainWindow(),
        content_bounds,
        tracking_area_rects: tracking
            .map(|tracking| {
                let rect = tracking.rect();
                Rect::new(
                    rect.origin.x,
                    rect.origin.y,
                    rect.size.width,
                    rect.size.height,
                )
            })
            .into_iter()
            .collect(),
        windowserver_is_onscreen: (window_number > 0)
            .then(|| {
                super::cg::window_by_id(WindowId(window_number as u32))
                    .ok()
                    .flatten()
                    .map(|window| window.is_on_screen)
            })
            .flatten(),
        nonactivating_panel: window
            .styleMask()
            .contains(NSWindowStyleMask::NonactivatingPanel),
        accepts_first_mouse: window
            .contentView()
            .is_some_and(|content| content.acceptsFirstMouse(None)),
        transient: window
            .collectionBehavior()
            .contains(objc2_app_kit::NSWindowCollectionBehavior::Transient),
        can_join_all_spaces: window
            .collectionBehavior()
            .contains(objc2_app_kit::NSWindowCollectionBehavior::CanJoinAllSpaces),
        ignores_cycle: window
            .collectionBehavior()
            .contains(objc2_app_kit::NSWindowCollectionBehavior::IgnoresCycle),
    }
}

fn engine_rect_to_appkit(rect: Rect) -> NSRect {
    let flip_height = primary_display_height();
    NSRect::new(
        NSPoint::new(
            rect.origin.x,
            flip_height - rect.origin.y - rect.size.height,
        ),
        NSSize::new(rect.size.width, rect.size.height),
    )
}

fn appkit_rect_to_engine(rect: NSRect) -> Rect {
    let flip_height = primary_display_height();
    Rect::new(
        rect.origin.x,
        flip_height - rect.origin.y - rect.size.height,
        rect.size.width,
        rect.size.height,
    )
}

fn primary_display_height() -> f64 {
    let marker = MainThreadMarker::new().expect("AppKit overlay geometry runs on main thread");
    objc2_app_kit::NSScreen::screens(marker)
        .objectAtIndex(0)
        .frame()
        .size
        .height
}
