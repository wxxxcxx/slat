//! The resident full-screen interaction overlay for one Space.
//!
//! One borderless non-activating panel covers the Space's owner display. Every
//! interactive handle is a `CALayer` inside it, and the private input shape is
//! the static union of those handle rectangles: clicks on a pill reach Spool,
//! every other pixel falls through to the application below. Decorations
//! (drag outlines, the maximized border) are pure drawing layers and never
//! enter the input shape.

use objc2::{
    ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::{Allocated, Retained},
};
use objc2_app_kit::{NSBackingStoreType, NSColor, NSEvent, NSPanel, NSView, NSWindowStyleMask};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CALayer;
use spool_domain::{
    BackdropPresentationSpec, BackdropSurface, BackdropSurfaceKey, InteractionPresentationSpec,
    Rect, SlotDragHandlePlacement,
};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::rc::Rc;

/// `CALayer` frames are bottom-left origin; handle pills sit above outlines.
const INTERACTIVE_Z: f64 = 1.0;
const DECORATION_Z: f64 = 0.0;

struct OverlayContentViewIvars {
    /// Shared with [`OverlayWindow`]. A mouse down on a handle freezes the
    /// static input shape until the matching mouse up, so a gesture that
    /// leaves the handle cannot see its shape shrink mid-drag.
    drag_active: Rc<Cell<bool>>,
}

define_class!(
    // SAFETY: NSView supports subclassing; this view only flips a shared flag.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = OverlayContentViewIvars]
    struct OverlayContentView;

    impl OverlayContentView {
        #[unsafe(method_id(initWithFrame:dragActive:))]
        fn init_with_frame_drag_active(
            this: Allocated<Self>,
            frame: NSRect,
            drag_active: *const c_void,
        ) -> Retained<Self> {
            // SAFETY: `with_frame` hands over exactly one `Rc::into_raw`.
            let drag_active = unsafe { Rc::from_raw(drag_active.cast::<Cell<bool>>()) };
            let this = this.set_ivars(OverlayContentViewIvars { drag_active });
            unsafe { msg_send![super(this), initWithFrame: frame] }
        }

        /// Spool is a background accessory app, so the first click on a handle
        /// must work without activating it.
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: Option<&NSEvent>) {
            self.ivars().drag_active.set(true);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: Option<&NSEvent>) {
            self.ivars().drag_active.set(false);
        }
    }
);

impl OverlayContentView {
    fn with_frame(frame: NSRect, drag_active: Rc<Cell<bool>>) -> Retained<Self> {
        let pointer = Rc::into_raw(drag_active).cast::<c_void>();
        let view: Allocated<Self> = unsafe { msg_send![Self::class(), alloc] };
        unsafe { msg_send![view, initWithFrame: frame, dragActive: pointer] }
    }
}

struct SlotLayer {
    layer: Retained<CALayer>,
    placement: SlotDragHandlePlacement,
}

struct DecorationLayer {
    layer: Retained<CALayer>,
    rect: Rect,
}

/// One resident overlay panel and its layer registry.
pub(crate) struct OverlayWindow {
    window: Retained<NSPanel>,
    content: Retained<OverlayContentView>,
    root: Retained<CALayer>,
    display_frame: Rect,
    presentation: InteractionPresentationSpec,
    drag_active: Rc<Cell<bool>>,
    /// The pill layer is created once and only hidden between presentations.
    slot_layer: Option<Retained<CALayer>>,
    slot: Option<SlotLayer>,
    decorations: BTreeMap<BackdropSurfaceKey, DecorationLayer>,
    /// Logical window-local shape currently installed. Empty means the private
    /// region is the off-window sentinel.
    applied_shape: Vec<Rect>,
    shape_installed: bool,
}

impl OverlayWindow {
    pub(crate) fn new(
        marker: MainThreadMarker,
        display_frame: Rect,
        presentation: InteractionPresentationSpec,
    ) -> Result<Self, String> {
        if display_frame.size.width <= 0.0 || display_frame.size.height <= 0.0 {
            return Err("the owner display has an empty frame".into());
        }
        let drag_active = Rc::new(Cell::new(false));
        let window = interaction_panel(
            marker,
            super::presentation::window_level(presentation.handle_window_level),
        );
        window.setCollectionBehavior(super::presentation::behavior(
            presentation.collection_behavior,
        ));
        window.setAcceptsMouseMovedEvents(true);
        window.setFrame_display(super::appkit::engine_rect_to_appkit(display_frame), false);
        let bounds = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(display_frame.size.width, display_frame.size.height),
        );
        let content = OverlayContentView::with_frame(bounds, Rc::clone(&drag_active));
        content.setWantsLayer(true);
        let root = content
            .layer()
            .ok_or_else(|| "the overlay content view did not create a layer".to_string())?;
        root.setFrame(bounds);
        window.setContentView(Some(&content));

        let mut overlay = Self {
            window,
            content,
            root,
            display_frame,
            presentation,
            drag_active,
            slot_layer: None,
            slot: None,
            decorations: BTreeMap::new(),
            applied_shape: Vec::new(),
            shape_installed: false,
        };
        // Install the empty shape before the first frame so the overlay can
        // never eat a click between orderFront and the first layout pass.
        overlay.recompute_shape()?;
        overlay.window.orderFrontRegardless();
        Ok(overlay)
    }

    pub(crate) const fn display_frame(&self) -> Rect {
        self.display_frame
    }

    pub(crate) fn set_display_frame(&mut self, display_frame: Rect) -> Result<(), String> {
        if self.display_frame == display_frame {
            return Ok(());
        }
        self.display_frame = display_frame;
        let bounds = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(display_frame.size.width, display_frame.size.height),
        );
        self.window
            .setFrame_display(super::appkit::engine_rect_to_appkit(display_frame), true);
        self.content.setFrame(bounds);
        self.root.setFrame(bounds);
        self.layout_layers();
        // Window-local coordinates changed even if the logical handle set did
        // not: always reinstall the region.
        self.shape_installed = false;
        self.recompute_shape()
    }

    /// Present this Space's Slot Drag Handle. `None` hides the pill but keeps
    /// both the layer and the overlay resident.
    pub(crate) fn present_slot_handle(
        &mut self,
        placement: Option<SlotDragHandlePlacement>,
    ) -> Result<(), String> {
        match placement {
            Some(placement) => {
                let layer = match &self.slot_layer {
                    Some(layer) => Retained::clone(layer),
                    None => {
                        let spec = self.presentation.slot_drag_handle;
                        let layer =
                            pill_layer(spec.fill_color, spec.fill_alpha, spec.corner_radius);
                        self.root.addSublayer(&layer);
                        self.slot_layer = Some(Retained::clone(&layer));
                        layer
                    }
                };
                layer.setFrame(self.layer_frame(placement.handle_rect));
                layer.setHidden(false);
                self.slot = Some(SlotLayer { layer, placement });
            }
            None => {
                if let Some(slot) = &self.slot {
                    slot.layer.setHidden(true);
                }
                self.slot = None;
            }
        }
        self.recompute_shape()
    }

    /// Present the pure-drawing backdrop surfaces owned by the Floating layer.
    /// `None` hides every decoration for a global pause; the overlays stay
    /// resident. These layers never contribute to the input shape.
    pub(crate) fn present_decorations(
        &mut self,
        surfaces: Option<&[BackdropSurface]>,
        presentation: &BackdropPresentationSpec,
    ) {
        let Some(surfaces) = surfaces else {
            for decoration in self.decorations.values() {
                decoration.layer.setHidden(true);
            }
            return;
        };
        let mut active = Vec::with_capacity(surfaces.len());
        for surface in surfaces {
            let Some(style) = presentation.overlay_style(surface.state) else {
                continue;
            };
            let layer = match self.decorations.get(&surface.key) {
                Some(decoration) => Retained::clone(&decoration.layer),
                None => {
                    let layer = CALayer::new();
                    layer.setBackgroundColor(None);
                    layer.setMasksToBounds(true);
                    self.root.addSublayer(&layer);
                    layer.setZPosition(DECORATION_Z);
                    layer
                }
            };
            layer.setFrame(self.layer_frame(surface.rect));
            layer.setCornerRadius(surface.corner_radius);
            match &style.border {
                Some(paint) => {
                    layer.setBorderWidth(style.border_width);
                    layer.setBorderColor(Some(
                        &super::presentation::backdrop_color(*paint).CGColor(),
                    ));
                }
                None => {
                    layer.setBorderWidth(0.0);
                    layer.setBorderColor(None);
                }
            }
            layer.setHidden(false);
            active.push((
                surface.key,
                DecorationLayer {
                    layer,
                    rect: surface.rect,
                },
            ));
        }
        let active_keys: Vec<_> = active.iter().map(|(key, _)| *key).collect();
        for (key, decoration) in std::mem::take(&mut self.decorations) {
            if !active_keys.contains(&key) {
                decoration.layer.removeFromSuperlayer();
            }
        }
        for (key, decoration) in active {
            self.decorations.insert(key, decoration);
        }
    }

    pub(crate) fn order_out(&self) {
        self.window.orderOut(None);
    }

    pub(crate) fn window(&self) -> &NSPanel {
        &self.window
    }

    pub(crate) fn shape_rects(&self) -> &[Rect] {
        &self.applied_shape
    }

    pub(crate) fn interactive_layer_count(&self) -> usize {
        usize::from(self.slot.is_some())
    }

    pub(crate) fn decoration_layer_count(&self) -> usize {
        self.decorations.len()
    }

    /// Forget a frozen gesture. The daemon calls this when it cancels pointer
    /// interactions (Space switch, pause, lost display) and sets the arrow
    /// cursor; the next presentation pass then recomputes the static union.
    pub(crate) fn release_drag_freeze(&mut self) -> Result<(), String> {
        if self.drag_active.replace(false) {
            self.recompute_shape()?;
        }
        Ok(())
    }

    fn recompute_shape(&mut self) -> Result<(), String> {
        if self.drag_active.get() {
            return Ok(());
        }
        let mut handles = Vec::with_capacity(1);
        if let Some(slot) = &self.slot {
            handles.push(slot.placement.handle_rect);
        }
        let shape = super::input_shape::window_local_rects(&handles, self.display_frame);
        if self.shape_installed && shape == self.applied_shape {
            return Ok(());
        }
        super::input_shape::apply(&self.window, &shape)?;
        self.applied_shape = shape;
        self.shape_installed = true;
        Ok(())
    }

    fn layout_layers(&mut self) {
        if let Some(slot) = &self.slot {
            slot.layer
                .setFrame(self.layer_frame(slot.placement.handle_rect));
        }
        for decoration in self.decorations.values() {
            decoration.layer.setFrame(self.layer_frame(decoration.rect));
        }
    }

    fn layer_frame(&self, engine_rect: Rect) -> NSRect {
        let local = super::input_shape::window_local_rect(engine_rect, self.display_frame);
        let appkit = super::input_shape::appkit_layer_rect(local, self.display_frame.size.height);
        NSRect::new(
            NSPoint::new(appkit.origin.x, appkit.origin.y),
            NSSize::new(appkit.size.width, appkit.size.height),
        )
    }
}

impl Drop for OverlayWindow {
    fn drop(&mut self) {
        self.window.orderOut(None);
    }
}

fn pill_layer(
    color: spool_domain::PresentationColor,
    alpha: f64,
    corner_radius: f64,
) -> Retained<CALayer> {
    let layer = CALayer::new();
    layer.setBackgroundColor(Some(
        &super::presentation::color(color)
            .colorWithAlphaComponent(alpha)
            .CGColor(),
    ));
    layer.setCornerRadius(corner_radius);
    layer.setMasksToBounds(true);
    layer.setZPosition(INTERACTIVE_Z);
    layer
}

pub(crate) fn interaction_panel(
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
