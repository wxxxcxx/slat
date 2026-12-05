use super::facts::{
    OverlayLayerFacts, OverlayPanelFacts, OverlayPanelWindowFacts, OverlaySlotHandleFacts,
    slot_handle_layer_visible,
};
use super::feedback::SlotGripFeedback;
use super::panel::{interaction_panel, place_layer};
use super::surface::{DecorationLayer, estimated_surface_bytes, overlay_decorations};
use crate::input_shape;
use crate::interaction_input::{InteractionContentView, ShapeState};
use crate::presentation;
use crate::slot_grip;
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::NSPanel;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CALayer;
use spool_domain::{
    BackdropPresentationSpec, BackdropSurface, BackdropSurfaceKey, InteractionPresentationSpec,
    Rect, SlotDragHandlePlacement, SpaceId,
};
use std::collections::BTreeMap;
use std::rc::Rc;

/// One resident overlay panel and its layer registries.
pub(crate) struct OverlayWindow {
    window: Retained<NSPanel>,
    content: Retained<InteractionContentView>,
    root: Retained<CALayer>,
    display_frame: Rect,
    presentation: InteractionPresentationSpec,
    decorations: BTreeMap<BackdropSurfaceKey, DecorationLayer>,
    /// The resident Slot Drag Handle: the grip layer is created once and
    /// recolored between rest, hover and pressed; the shape rides the shared
    /// `ShapeState` the content view freezes between mouse down and mouse up
    /// (ADR-0029).
    slot_layer: Option<Retained<CALayer>>,
    slot: Option<SlotDragHandlePlacement>,
    /// The grip's visual state, shared with the content view's press hook.
    feedback: Rc<SlotGripFeedback>,
    /// Whether the shape capability concluded "supported" for this process.
    /// `false` fails closed: the handle layer is never shown and no shape is
    /// installed, so the panel stays click-through (no invisible hit area, no
    /// second presenter).
    handles_enabled: bool,
    /// The shape failure that disabled handles, recorded once per episode.
    shape_failure: Option<String>,
}

impl OverlayWindow {
    /// The explicit form, used by the probes to exercise both capability
    /// outcomes deterministically. `handles_enabled` is the input-shape
    /// conclusion; `false` keeps the overlay drawing decorations but never
    /// shows the handle or installs a shape (fail closed).
    pub(crate) fn new_with_handles(
        marker: MainThreadMarker,
        display_frame: Rect,
        presentation: InteractionPresentationSpec,
        handles_enabled: bool,
    ) -> Result<Self, String> {
        if display_frame.size.width <= 0.0 || display_frame.size.height <= 0.0 {
            return Err("the owner display has an empty frame".into());
        }
        let window = interaction_panel(
            marker,
            presentation::window_level(presentation.handle_window_level),
        );
        window.setCollectionBehavior(presentation::behavior(presentation.collection_behavior));
        // Mouse-transparent until the handle reveal path installs a matching
        // shape (and mouse-transparent again the moment the handle hides). A
        // window that accepts clicks before its shape is in place would eat
        // every click over the panel frame.
        window.setIgnoresMouseEvents(true);
        // The global pointer monitor never sees events dispatched to this
        // process's own windows (AppKit rule), so once the revealed shape
        // makes the panel hit-testable, the hover reveal machine is fed by the
        // LOCAL monitor — which needs the panel to accept mouse-moved events.
        // Without this flag, moving inside a revealed handle would starve the
        // machine and the exit debounce would never run.
        window.setAcceptsMouseMovedEvents(true);
        window.setFrame_display(crate::appkit::engine_rect_to_appkit(display_frame), false);
        let bounds = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(display_frame.size.width, display_frame.size.height),
        );
        let shape = Rc::new(ShapeState::new(display_frame));
        shape.set_window_number(window.windowNumber());
        let content = InteractionContentView::with_frame(bounds, Rc::clone(&shape));
        content.setWantsLayer(true);
        let feedback = Rc::new(SlotGripFeedback::new());
        content.set_press_hook({
            let feedback = Rc::clone(&feedback);
            Box::new(move |pressed| feedback.set_pressed(pressed))
        });
        let root = content
            .layer()
            .ok_or_else(|| "the overlay content view did not create a layer".to_string())?;
        place_layer(&root, bounds);
        window.setContentView(Some(&content));

        Ok(Self {
            window,
            content,
            root,
            display_frame,
            presentation,
            decorations: BTreeMap::new(),
            slot_layer: None,
            slot: None,
            feedback,
            handles_enabled,
            shape_failure: None,
        })
    }

    /// The installed input shape in window-local points. Empty while no
    /// revealed handle owns clicks.
    pub(crate) fn input_shape_rects(&self) -> Vec<Rect> {
        if !self.effective_handles() {
            return Vec::new();
        }
        self.shape_state().applied().to_vec()
    }

    fn shape_state(&self) -> Rc<ShapeState> {
        self.content.shape_state()
    }

    fn effective_handles(&self) -> bool {
        self.handles_enabled && self.shape_failure.is_none()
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
            .setFrame_display(crate::appkit::engine_rect_to_appkit(display_frame), true);
        place_layer(&self.root, bounds);
        // The shape's pinned screen rectangles are re-expressed against the new
        // frame so a visible handle never slides with the panel (ShapeModel's
        // rule, now applying to the Overlay's own shape).
        self.shape_state().set_window_frame(display_frame);
        self.layout_layers();
        self.place_slot_handle();
        Ok(())
    }
}

/// The handle facts one panel reports for one placement (ticket 142, D2).
///
/// The reveal verdict reported to the contract probe is the *effective* one:
/// the presenter's capability, the daemon's verdict and the layer's own
/// visibility, all three. Reporting the daemon's verdict alone would hide a
/// layer that drew without permission, and reporting the layer alone would
/// hide a reveal that never reached the screen.
pub(crate) fn slot_handle_facts(
    placement: &spool_domain::SlotDragHandlePlacement,
    handles_enabled: bool,
    layer_visible: bool,
    input_shape_rects: Vec<Rect>,
) -> OverlaySlotHandleFacts {
    OverlaySlotHandleFacts {
        rect: placement.handle_rect,
        layer_visible,
        revealed: handles_enabled && placement.revealed && layer_visible,
        input_shape_rects,
    }
}

impl OverlayWindow {
    /// Present the pure-drawing backdrop surfaces owned by the Floating layer.
    /// `None` hides every decoration for a global pause; the overlays stay
    /// resident. These layers never contribute to the input shape.
    pub(crate) fn present_decorations(
        &mut self,
        surfaces: Option<&[BackdropSurface]>,
        presentation: &BackdropPresentationSpec,
    ) {
        let Some(surfaces) = surfaces else {
            // A global pause drops the layers instead of hiding them: the
            // diagnostics count and the "no residual layer" contract should
            // both be true without a later clear.
            for (_, decoration) in std::mem::take(&mut self.decorations) {
                decoration.layer.removeFromSuperlayer();
            }
            return;
        };
        let plan = overlay_decorations(presentation, surfaces);
        let mut next = BTreeMap::new();
        for (key, spec) in &plan {
            let layer = match self.decorations.remove(key) {
                Some(decoration) => decoration.layer,
                None => {
                    let layer = CALayer::new();
                    layer.setBackgroundColor(None);
                    layer.setMasksToBounds(true);
                    self.root.addSublayer(&layer);
                    layer.setZPosition(self.presentation.decoration_layer_z);
                    layer
                }
            };
            let frame = self.layer_frame(spec.rect);
            place_layer(&layer, frame);
            layer.setCornerRadius(spec.corner_radius);
            layer.setBorderWidth(spec.paint.border_width);
            layer.setBorderColor(Some(
                &presentation::backdrop_color(spec.paint.border).CGColor(),
            ));
            layer.setHidden(false);
            next.insert(
                *key,
                DecorationLayer {
                    layer,
                    state: spec.state,
                    rect: spec.rect,
                },
            );
        }
        for (_, leftover) in std::mem::take(&mut self.decorations) {
            leftover.layer.removeFromSuperlayer();
        }
        self.decorations = next;
    }

    /// Present the resident Slot Drag Handle for this Space (ADR-0043, ticket
    /// 03).
    ///
    /// `None` retracts the placement: the layer is hidden and no shape is
    /// installed. `Some(placement)` draws nothing until the daemon reveals it
    /// (ADR-0043 §3): the layer is hidden, no shape is installed and the panel
    /// stays fully click-through for as long as `revealed` is false, so an
    /// idle Space shows no grip at all. A revealed placement draws the dots,
    /// brightens them for hover and flashes them pressed from the content
    /// view's mouse down. The layer still hides whenever every pixel of the
    /// hit rect is covered (empty visible rects) or the input-shape capability
    /// is off — dots must never draw over a covering window.
    ///
    /// While revealed the installed shape is the placement's visible
    /// rectangles — the pixels no other window covers — so a click on a
    /// covered pixel reaches the covering window, never Spool (ADR-0043 §4).
    /// Every other pixel of the full-screen panel passes through.
    pub(crate) fn present_slot_handle(
        &mut self,
        placement: Option<SlotDragHandlePlacement>,
        presentation: &InteractionPresentationSpec,
    ) -> Result<(), String> {
        let Some(placement) = placement else {
            self.hide_slot_handle();
            return Ok(());
        };
        let z = self
            .presentation
            .handle_layer_z
            .max(presentation.handle_layer_z);
        let revealed = self.effective_handles() && placement.revealed;
        // Nothing draws before the reveal: an idle Space must show no grip,
        // so the layer is only ever visible while the daemon says so *and* at
        // least one uncovered pixel exists (ADR-0043 §3; ticket 142, D2).
        let visible = slot_handle_layer_visible(
            self.effective_handles(),
            placement.revealed,
            &placement.visible_rects,
        );
        let layer = match &self.slot_layer {
            Some(layer) => Retained::clone(layer),
            None => {
                let spec = presentation.slot_drag_handle;
                let layer = slot_grip::slot_grip_layer(&spec, z);
                self.root.addSublayer(&layer);
                self.slot_layer = Some(Retained::clone(&layer));
                self.feedback.set_layer(layer.clone(), spec);
                layer
            }
        };
        layer.setZPosition(z);
        layer.setHidden(!visible);
        // The handle rect can move between placements (a layout pass, a
        // display change); position through the funnel on every presentation.
        self.slot = Some(placement.clone());
        self.place_slot_handle();
        self.feedback.set_revealed(revealed);
        if !revealed {
            self.hide_slot_handle_shape();
            return Ok(());
        }
        self.install_slot_handle_shape(&placement)
    }

    /// Install the revealed handle's shape: the visible rectangles translated
    /// into this panel's window-local coordinates. On any shape failure the
    /// presenter fails closed (ADR-0029's dangerous direction): the handle
    /// hides, the panel goes back to fully click-through, and the episode is
    /// recorded once.
    fn install_slot_handle_shape(
        &mut self,
        placement: &SlotDragHandlePlacement,
    ) -> Result<(), String> {
        let shape = self.shape_state();
        shape.set_window_frame(self.display_frame);
        let result = shape.set_handles(placement.visible_rects.clone());
        if result.is_err() {
            self.fail_slot_handle();
            return result;
        }
        // Only now may the panel accept clicks: the installed shape is the
        // sole thing keeping every non-handle pixel click-through.
        self.window.setIgnoresMouseEvents(false);
        result
    }

    fn hide_slot_handle(&mut self) {
        if let Some(layer) = &self.slot_layer {
            layer.setHidden(true);
        }
        self.slot = None;
        self.feedback.set_revealed(false);
        self.hide_slot_handle_shape();
    }

    fn hide_slot_handle_shape(&mut self) {
        let _ = self.shape_state().set_handles(Vec::new());
        self.window.setIgnoresMouseEvents(true);
    }

    /// A stale or uninstallable input shape could eat clicks: hide the handle
    /// and make the panel mouse-transparent for the rest of the episode
    /// (ADR-0043 fail closed, mirroring the Underlay's `fail_handles`).
    ///
    /// The error text lives on the presenter's diagnostics; the overlay only
    /// needs the closed state, so the stored string is a flag.
    pub(crate) fn fail_slot_handle(&mut self) {
        if let Some(layer) = &self.slot_layer {
            layer.setHidden(true);
        }
        self.hide_slot_handle_shape();
        self.shape_failure = Some("slot handle input shape failed".to_string());
    }

    /// Drop every Slot Drag Handle layer and shape. Global pause, retirement
    /// and rebuild paths use this; decorations stay untouched.
    pub(crate) fn clear_slot_handle(&mut self) {
        self.hide_slot_handle();
        if let Some(layer) = self.slot_layer.take() {
            layer.removeFromSuperlayer();
        }
        self.feedback.clear_layer();
    }

    /// Forget a frozen gesture. The daemon cancels pointer interactions by
    /// resetting the cursor; a freeze released here must re-install the
    /// current handle shape, or leave the panel click-through when the
    /// resident placement is hidden.
    pub(crate) fn release_slot_drag_freeze(&mut self) -> Result<(), String> {
        let placement = self.slot.clone();
        // The daemon cancels pointer interactions without a matching mouse
        // up (Space switch, pause, lost display): the pressed color must not
        // stick to a drag that never happened.
        self.feedback.set_pressed(false);
        self.shape_state().release_freeze()?;
        match placement {
            Some(placement) if self.effective_handles() && placement.revealed => {
                self.install_slot_handle_shape(&placement)
            }
            _ => {
                self.hide_slot_handle_shape();
                Ok(())
            }
        }
    }

    pub(crate) fn estimated_surface_bytes(&self) -> u64 {
        estimated_surface_bytes(self.display_frame, self.window.backingScaleFactor())
    }

    pub(crate) fn order_out(&self) {
        self.window.orderOut(None);
    }

    /// The binding moment: only called when this Space is visible.
    pub(crate) fn order_in(&self) {
        self.window.orderFrontRegardless();
    }

    pub(crate) fn window_number(&self) -> isize {
        self.window.windowNumber()
    }

    pub(crate) fn window(&self) -> &NSPanel {
        &self.window
    }

    pub(crate) fn decoration_layer_count(&self) -> usize {
        self.decorations.len()
    }

    /// Idle-state facts for this panel. `visible_layer_count` counts the
    /// decorations the panel is actually drawing right now; the input shape is
    /// reported empty unless a revealed handle owns clicks right now.
    pub(crate) fn panel_facts(&self, space: SpaceId) -> OverlayPanelFacts {
        let layer_revealed = self
            .slot_layer
            .as_ref()
            .is_some_and(|layer| !layer.isHidden());
        let slot_handle = self.slot.as_ref().map(|placement| {
            slot_handle_facts(
                placement,
                self.effective_handles(),
                layer_revealed,
                self.input_shape_rects(),
            )
        });
        OverlayPanelFacts::from_parts(
            OverlayPanelWindowFacts {
                space,
                number: self.window.windowNumber(),
                frame: self.display_frame,
                level: self.window.level(),
                is_visible: self.window.isVisible(),
                ignores_mouse_events: self.window.ignoresMouseEvents(),
            },
            self.decorations
                .iter()
                .map(|(key, decoration)| OverlayLayerFacts {
                    key: *key,
                    state: decoration.state,
                    rect: decoration.rect,
                    hidden: decoration.layer.isHidden(),
                })
                .collect(),
            slot_handle,
        )
    }

    fn layout_layers(&mut self) {
        for decoration in self.decorations.values() {
            let frame = self.layer_frame(decoration.rect);
            place_layer(&decoration.layer, frame);
        }
        self.place_slot_handle();
    }

    /// Position the resident handle layer inside the panel's layer coordinate
    /// space. The engine rectangle is global top-left; the layer frame is the
    /// panel's bottom-left origin (the same funnel every member uses).
    fn place_slot_handle(&self) {
        if let (Some(layer), Some(placement)) = (&self.slot_layer, &self.slot) {
            let rect = input_shape::appkit_layer_rect(
                input_shape::window_local_rect(placement.handle_rect, self.display_frame),
                self.display_frame.size.height,
            );
            place_layer(
                layer,
                NSRect::new(
                    NSPoint::new(rect.origin.x, rect.origin.y),
                    NSSize::new(rect.size.width, rect.size.height),
                ),
            );
        }
    }

    fn layer_frame(&self, engine_rect: Rect) -> NSRect {
        let local = input_shape::window_local_rect(engine_rect, self.display_frame);
        let appkit = input_shape::appkit_layer_rect(local, self.display_frame.size.height);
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
