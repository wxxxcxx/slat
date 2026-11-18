//! AppKit drag target and split-handle overlays. All Apple objects stay here.

use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSCursor, NSTrackingArea, NSTrackingAreaOptions,
    NSVisualEffectView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use spool_domain::{
    InteractionPresentationSpec, InteractionPresenting, NodeId, PointerCursor, Rect, SpaceId,
    SplitHandlePlacement, needs_placement,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq)]
pub struct InteractionWindowAttributes {
    pub window_number: isize,
    pub frame: Rect,
    pub level: isize,
    pub ignores_mouse_events: bool,
    pub is_visible: bool,
    pub content_bounds: Rect,
    pub tracking_area_rects: Vec<Rect>,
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
    window: Retained<NSWindow>,
    content: Retained<objc2_app_kit::NSView>,
    pill: Retained<objc2_app_kit::NSView>,
    tracking: Option<Retained<NSTrackingArea>>,
    placed_rect: Option<Rect>,
}

/// Production overlays for the drag preview and every split-handle gap.
pub struct SystemInteraction {
    marker: MainThreadMarker,
    drag_window: Retained<NSWindow>,
    drag_effect: Retained<NSVisualEffectView>,
    drag_aura: Retained<objc2_app_kit::NSView>,
    drag_placed_rect: Option<Rect>,
    handles: BTreeMap<HandleKey, SplitHandleWindow>,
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
        let drag_effect =
            NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(marker), frame);
        drag_effect.setMaterial(super::presentation::material(presentation.material));
        drag_effect.setBlendingMode(super::presentation::blending(presentation.blending));
        drag_effect.setState(super::presentation::state(presentation.state));
        drag_effect.setWantsLayer(true);
        if let Some(layer) = drag_effect.layer() {
            layer.setCornerRadius(presentation.corner_radius);
            layer.setMasksToBounds(true);
        }
        let drag_aura =
            objc2_app_kit::NSView::initWithFrame(objc2_app_kit::NSView::alloc(marker), frame);
        drag_aura.setWantsLayer(true);
        if let Some(layer) = drag_aura.layer() {
            layer.setCornerRadius(presentation.corner_radius);
            layer.setMasksToBounds(true);
            layer.setBorderWidth(presentation.border_width);
            let accent = super::presentation::color(presentation.accent_color);
            layer.setBorderColor(Some(&accent.CGColor()));
            layer.setBackgroundColor(Some(
                &accent
                    .colorWithAlphaComponent(presentation.fill_alpha)
                    .CGColor(),
            ));
        }
        drag_effect.addSubview(&drag_aura);
        drag_window.setContentView(Some(&drag_effect));
        Ok(Self {
            marker,
            drag_window,
            drag_effect,
            drag_aura,
            drag_placed_rect: None,
            handles: BTreeMap::new(),
            cursor: PointerCursor::Arrow,
            presentation,
        })
    }

    pub fn drag_overlay_attributes(&self) -> InteractionWindowAttributes {
        window_attributes(&self.drag_window, None)
    }

    pub fn split_handle_attributes(&self) -> Vec<InteractionWindowAttributes> {
        self.handles
            .values()
            .map(|handle| window_attributes(&handle.window, handle.tracking.as_ref()))
            .collect()
    }

    pub const fn current_cursor(&self) -> PointerCursor {
        self.cursor
    }
}

impl InteractionPresenting for SystemInteraction {
    fn present_drag_target(&mut self, target: Option<Rect>) {
        let Some(target) = target else {
            self.drag_window.orderOut(None);
            return;
        };
        if !needs_placement(self.drag_placed_rect, self.drag_window.isVisible(), target) {
            return;
        }
        self.drag_placed_rect = Some(target);
        let frame = engine_rect_to_appkit(target);
        self.drag_window.setFrame_display(frame, true);
        self.drag_effect
            .setFrame(NSRect::new(NSPoint::new(0.0, 0.0), frame.size));
        self.drag_aura.setFrame(self.drag_effect.bounds());
        self.drag_window.orderFrontRegardless();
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
        // Transient windows in other Spaces stay allocated but hidden. The
        // current Space's pills are the only visible interaction surfaces.
        for handle in self.handles.values() {
            handle.window.orderOut(None);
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

    fn set_cursor(&mut self, cursor: PointerCursor) {
        self.cursor = cursor;
        #[allow(deprecated)]
        match cursor {
            PointerCursor::Arrow => NSCursor::arrowCursor().set(),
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
        let window = borderless_window(
            marker,
            false,
            super::presentation::window_level(presentation.handle_window_level),
        );
        window.setCollectionBehavior(super::presentation::behavior(
            presentation.collection_behavior,
        ));
        window.setAcceptsMouseMovedEvents(true);
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
        let content =
            objc2_app_kit::NSView::initWithFrame(objc2_app_kit::NSView::alloc(marker), frame);
        content.setWantsLayer(true);
        let pill =
            objc2_app_kit::NSView::initWithFrame(objc2_app_kit::NSView::alloc(marker), frame);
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

fn tracking_options() -> NSTrackingAreaOptions {
    NSTrackingAreaOptions::MouseEnteredAndExited
        | NSTrackingAreaOptions::MouseMoved
        | NSTrackingAreaOptions::CursorUpdate
        | NSTrackingAreaOptions::ActiveAlways
        | NSTrackingAreaOptions::EnabledDuringMouseDrag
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
    InteractionWindowAttributes {
        window_number: window.windowNumber(),
        frame: appkit_rect_to_engine(window.frame()),
        level: window.level(),
        ignores_mouse_events: window.ignoresMouseEvents(),
        is_visible: window.isVisible(),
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
