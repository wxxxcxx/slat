//! AppKit Slot Drag and split-handle overlays. All Apple objects stay here.
//!
//! Slot Drag Handles live on the per-Space Floating overlay (one resident
//! window per Space). Split Handles still use their own windows until the next
//! slice moves them onto the same overlay.

use objc2::{
    AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::{Allocated, Retained},
};
use objc2_app_kit::{
    NSCursor, NSEvent, NSPanel, NSTrackingArea, NSTrackingAreaOptions, NSView, NSWindow,
    NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CALayer;
use spool_domain::{
    BackdropPresentationSpec, BackdropSurface, DiagnosticEvent, DiagnosticLevel,
    DiagnosticsReporting, DisplayAndSpaceReading, InteractionPresentationSpec,
    InteractionPresenting, NodeId, PointerCursor, Rect, SlotDragHandlePlacement, SpaceId,
    SplitHandlePlacement, WindowId,
};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use super::input_shape;
use super::overlay::OverlayWindow;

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
            self.addCursorRect_cursor(self.bounds(), &self.cursor());
        }

        /// Cursor rects only apply to the key window, and Spool is a
        /// background accessory application, so its overlays must answer the
        /// tracking area's cursor update themselves. Without this the handle
        /// is invisible until it is grabbed: nothing tells the pointer it is
        /// over Spool's handle.
        #[allow(deprecated)]
        #[unsafe(method(cursorUpdate:))]
        fn cursor_update(&self, _event: Option<&NSEvent>) {
            self.cursor().set();
        }

        #[allow(deprecated)]
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: Option<&NSEvent>) {
            self.cursor().set();
        }
    }
);

impl FirstMouseInteractionView {
    #[allow(deprecated)]
    fn cursor(&self) -> Retained<NSCursor> {
        match self.ivars().cursor.get() {
            HandleCursor::HorizontalResize => NSCursor::resizeLeftRightCursor(),
            HandleCursor::VerticalResize => NSCursor::resizeUpDownCursor(),
            HandleCursor::OpenHand => NSCursor::openHandCursor(),
        }
    }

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
    /// The installed window-local shape in top-left points. Empty means every
    /// click passes through.
    pub input_shape_rects: Vec<Rect>,
    /// Handle pills that contribute to the input shape.
    pub interactive_layer_count: usize,
    /// Pure-drawing layers (drag outlines, maximized border); never clickable.
    pub decoration_layer_count: usize,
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
    /// The thumb is a layer, not a subview: a decoration subview that covers
    /// the content would otherwise be the hit view, so `acceptsFirstMouse:`
    /// would be answered by a plain `NSView` (which returns NO) instead of by
    /// the interaction view while Spool is inactive.
    pill: Retained<CALayer>,
    tracking: Option<Retained<NSTrackingArea>>,
    placed_rect: Option<Rect>,
}

/// The private input shape capability, proven once for the process.
#[derive(Debug, Clone, PartialEq, Eq)]
enum InputShapeCapability {
    Supported,
    Unsupported(String),
}

/// Production overlays for Slot Drag and every split handle.
pub struct SystemInteraction {
    marker: MainThreadMarker,
    handles: BTreeMap<HandleKey, SplitHandleWindow>,
    /// One resident Floating overlay per Known Space. Space switches never
    /// destroy these windows; macOS hides and shows each through its Space
    /// collection affinity.
    overlays: BTreeMap<SpaceId, OverlayWindow>,
    cursor: PointerCursor,
    presentation: InteractionPresentationSpec,
    backdrop_presentation: BackdropPresentationSpec,
    diagnostics: Option<Box<dyn DiagnosticsReporting>>,
    capability: InputShapeCapability,
    /// A shape installed after the self-check failed. The overlay is retired
    /// and never recreated: a stale region could eat clicks.
    shape_failure: Option<String>,
}

impl SystemInteraction {
    pub fn new(presentation: InteractionPresentationSpec) -> Result<Self, String> {
        Self::create(presentation, BackdropPresentationSpec::default(), None)
    }

    /// Composition-root entry: the same probe, recorded once on the daemon's
    /// `desktop` diagnostics, and the backdrop spec the Floating surfaces use.
    pub fn new_with_diagnostics(
        presentation: InteractionPresentationSpec,
        backdrop_presentation: BackdropPresentationSpec,
        diagnostics: Box<dyn DiagnosticsReporting>,
    ) -> Result<Self, String> {
        Self::create(presentation, backdrop_presentation, Some(diagnostics))
    }

    fn create(
        presentation: InteractionPresentationSpec,
        backdrop_presentation: BackdropPresentationSpec,
        diagnostics: Option<Box<dyn DiagnosticsReporting>>,
    ) -> Result<Self, String> {
        let marker = MainThreadMarker::new().ok_or_else(|| {
            "interaction overlays must be created on the AppKit main thread".to_string()
        })?;
        let capability = match &diagnostics {
            Some(diagnostics) => capability(input_shape::ensure_supported_with_diagnostics(
                marker,
                diagnostics.as_ref(),
            )),
            None => capability(input_shape::ensure_supported(marker)),
        };
        Ok(Self {
            marker,
            handles: BTreeMap::new(),
            overlays: BTreeMap::new(),
            cursor: PointerCursor::Arrow,
            presentation,
            backdrop_presentation,
            diagnostics,
            capability,
            shape_failure: None,
        })
    }

    pub fn split_handle_attributes(&self) -> Vec<InteractionWindowAttributes> {
        self.handles
            .values()
            .map(|handle| window_attributes(&handle.window, handle.tracking.as_ref()))
            .collect()
    }

    /// Per-Space overlay diagnostics: window, shape, and layer counts.
    pub fn overlay_attributes(&self) -> Vec<InteractionWindowAttributes> {
        self.overlays
            .values()
            .map(|overlay| {
                let mut attributes = window_attributes(overlay.window(), None);
                attributes.input_shape_rects = overlay.shape_rects().to_vec();
                attributes.interactive_layer_count = overlay.interactive_layer_count();
                attributes.decoration_layer_count = overlay.decoration_layer_count();
                attributes
            })
            .collect()
    }

    pub const fn current_cursor(&self) -> PointerCursor {
        self.cursor
    }

    fn input_shape_ready(&self) -> bool {
        matches!(self.capability, InputShapeCapability::Supported) && self.shape_failure.is_none()
    }

    /// Fail closed: retire every overlay and never build another one. A stale
    /// input shape is the dangerous direction (it eats clicks), so the window
    /// must disappear rather than keep a region that no longer matches.
    fn fail_input_shape(&mut self, error: String) {
        if self.shape_failure.is_none() {
            self.shape_failure = Some(error.clone());
            if let Some(diagnostics) = &self.diagnostics {
                let mut fields = BTreeMap::new();
                fields.insert("reason".into(), error);
                diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Error,
                    "interaction overlay input shape failed",
                    fields,
                    BTreeMap::new(),
                ));
            }
        }
        self.overlays.clear();
    }

    /// The Space's unique owner display. Overlay creation is a Visible Space
    /// path: a Space no display currently shows has no owner, so it never gets
    /// a window from a background reconcile.
    fn overlay_display_frame(&self, space: SpaceId, hint: Option<Rect>) -> Option<Rect> {
        if let Some(overlay) = self.overlays.get(&space)
            && hint.is_none_or(|rect| overlay.display_frame().contains_rect(rect))
        {
            return Some(overlay.display_frame());
        }
        let displays = super::system_desktop::SystemDesktop::new()
            .displays()
            .ok()?;
        spool_domain::presentation_owner_display(&displays, space).map(|display| display.frame)
    }

    fn ensure_overlay(&mut self, space: SpaceId, hint: Option<Rect>) -> Option<&mut OverlayWindow> {
        if !self.input_shape_ready() {
            return None;
        }
        let display_frame = self.overlay_display_frame(space, hint)?;
        if let Some(overlay) = self.overlays.get_mut(&space) {
            if overlay.display_frame() != display_frame
                && let Err(error) = overlay.set_display_frame(display_frame)
            {
                self.fail_input_shape(error);
                return None;
            }
            return self.overlays.get_mut(&space);
        }
        match OverlayWindow::new(self.marker, display_frame, self.presentation) {
            Ok(overlay) => {
                self.overlays.insert(space, overlay);
                self.overlays.get_mut(&space)
            }
            Err(error) => {
                self.fail_input_shape(error);
                None
            }
        }
    }

    /// Present the Floating decorations owned by this Space's overlay. The
    /// daemon still calls one `BackdropPresenting::present`; the composition
    /// root routes the Floating surfaces here.
    pub fn present_overlay_surfaces(
        &mut self,
        space: Option<SpaceId>,
        surfaces: &[BackdropSurface],
    ) {
        let presentation = self.backdrop_presentation;
        let Some(space) = space else {
            for overlay in self.overlays.values_mut() {
                overlay.present_decorations(None, &presentation);
            }
            return;
        };
        let hint = surfaces
            .iter()
            .find(|surface| presentation.overlay_style(surface.state).is_some())
            .map(|surface| surface.rect);
        if let Some(overlay) = self.ensure_overlay(space, hint) {
            overlay.present_decorations(Some(surfaces), &presentation);
        }
    }
}

impl InteractionPresenting for SystemInteraction {
    fn update_slot_drag_handle(&mut self, placement: Option<SlotDragHandlePlacement>) {
        match placement {
            Some(placement) => {
                let space = placement.space_id;
                self.update_slot_drag_handle_for_space(space, Some(placement));
            }
            // Legacy entry point without a Space: hide every resident handle
            // without destroying any overlay. The daemon uses the per-Space
            // entry.
            None => {
                let mut error = None;
                for overlay in self.overlays.values_mut() {
                    if let Err(failure) = overlay.present_slot_handle(None) {
                        error = Some(failure);
                        break;
                    }
                }
                if let Some(error) = error {
                    self.fail_input_shape(error);
                }
            }
        }
    }

    fn update_slot_drag_handle_for_space(
        &mut self,
        space: SpaceId,
        placement: Option<SlotDragHandlePlacement>,
    ) {
        let Some(placement) = placement else {
            let error = self
                .overlays
                .get_mut(&space)
                .and_then(|overlay| overlay.present_slot_handle(None).err());
            if let Some(error) = error {
                self.fail_input_shape(error);
            }
            return;
        };
        debug_assert_eq!(
            placement.space_id, space,
            "the Slot Drag Handle placement must belong to the updated Space"
        );
        let hint = placement.handle_rect;
        let error = match self.ensure_overlay(space, Some(hint)) {
            Some(overlay) => overlay.present_slot_handle(Some(placement)).err(),
            None => None,
        };
        if let Some(error) = error {
            self.fail_input_shape(error);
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
        // Refresh only this Space's surfaces. Other Spaces keep their windows:
        // macOS owns their visibility through Space collection affinity, so a
        // Space switch never needs an orderOut/orderFront round trip.
        let marker = self.marker;
        let specification = self.presentation;
        for placement in placements {
            let key = HandleKey {
                space_id,
                split_id: placement.split_id,
                left_child_index: placement.left_child_index,
            };
            let handle = self
                .handles
                .entry(key)
                .or_insert_with(|| SplitHandleWindow::new(marker, placement, specification));
            if handle.placed_rect == Some(placement.handle_rect) && handle.window.isVisible() {
                continue;
            }
            handle.placed_rect = Some(placement.handle_rect);
            let frame = super::appkit::engine_rect_to_appkit(placement.handle_rect);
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

    fn retain_split_handle_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        // This is the only bulk destruction path for interaction windows.
        // Callers pass the Known Space set; an empty set retires everything.
        self.handles.retain(|key, handle| {
            if spaces.contains(&key.space_id) {
                return true;
            }
            handle.window.orderOut(None);
            false
        });
        let retired: Vec<_> = self
            .overlays
            .keys()
            .filter(|space| !spaces.contains(space))
            .copied()
            .collect();
        for space in retired {
            if let Some(overlay) = self.overlays.remove(&space) {
                overlay.order_out();
            }
        }
    }

    fn set_cursor(&mut self, cursor: PointerCursor) {
        self.cursor = cursor;
        // The daemon cancels gestures by setting the arrow cursor. That is the
        // one signal that a frozen drag shape must be released even if the
        // matching mouse up never arrived (Space switch, pause, lost display).
        if cursor == PointerCursor::Arrow {
            let mut error = None;
            for overlay in self.overlays.values_mut() {
                if let Err(failure) = overlay.release_drag_freeze() {
                    error = Some(failure);
                    break;
                }
            }
            if let Some(error) = error {
                self.fail_input_shape(error);
            }
        }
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

fn capability(result: Result<(), String>) -> InputShapeCapability {
    match result {
        Ok(()) => InputShapeCapability::Supported,
        Err(error) => InputShapeCapability::Unsupported(error),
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
        let window = super::overlay::interaction_panel(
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
        let pill = CALayer::new();
        pill.setBackgroundColor(Some(
            &super::presentation::color(spool_domain::PresentationColor::Label)
                .colorWithAlphaComponent(presentation.handle_thumb_alpha)
                .CGColor(),
        ));
        pill.setCornerRadius(presentation.handle_corner_radius);
        pill.setMasksToBounds(true);
        if let Some(layer) = content.layer() {
            layer.addSublayer(&pill);
        }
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

pub(crate) fn window_attributes(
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
        frame: super::appkit::appkit_rect_to_engine(window.frame()),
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
        input_shape_rects: Vec::new(),
        interactive_layer_count: 0,
        decoration_layer_count: 0,
    }
}
