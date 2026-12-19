use super::facts::{OverlaySlotHandleFacts, slot_handle_layer_visible};
use super::feedback::SlotGripFeedback;
use super::focus_ring::FocusRingRegistry;
use super::panel::{interaction_panel, place_layer};
use super::split::SplitMembers;
use super::surface::{DecorationLayer, estimated_surface_bytes, overlay_decorations};
use super::swap_badge::SwapBadge;
use crate::interaction_input::{InteractionContentView, ShapeState};
use crate::presentation;
use crate::slot_grip;
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::NSPanel;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CALayer;
use spool_domain::{
    BackdropPresentationSpec, BackdropSurface, BackdropSurfaceKey, InteractionPresentationSpec,
    Rect, SlotDragHandlePlacement, SpaceId, SplitHandlePlacement,
};
use std::collections::BTreeMap;
use std::rc::Rc;

/// One resident overlay panel and its layer registries.
pub(crate) struct OverlayWindow {
    /// `pub(super)` members are read (never written) by `overlay::layout`,
    /// which owns the panel's fact assembly and layer placement.
    pub(super) window: Retained<NSPanel>,
    content: Retained<InteractionContentView>,
    pub(super) root: Retained<CALayer>,
    pub(super) display_frame: Rect,
    pub(super) presentation: InteractionPresentationSpec,
    pub(super) decorations: BTreeMap<BackdropSurfaceKey, DecorationLayer>,
    /// The active drop target's swap badge, riding that surface's decoration.
    swap_badge: Option<Rc<SwapBadge>>,
    /// The resident Slot Drag Handle: the grip layer is created once and
    /// recolored between rest, hover and pressed; the shape rides the shared
    /// `ShapeState` the content view freezes between mouse down and mouse up
    /// (ADR-0029).
    pub(super) slot_layer: Option<Retained<CALayer>>,
    pub(super) slot: Option<SlotDragHandlePlacement>,
    /// The Space's Split Dividers (ADR-0045). They share this panel's single
    /// input shape with the Slot Drag Handle: whichever members are revealed
    /// contribute their reachable pixels, and an empty union makes the whole
    /// panel click-through again.
    pub(super) splits: SplitMembers,
    /// The transient focus rings this panel is playing (ADR-0038 §2, ticket
    /// 03). Pure drawing: no ring ever joins the input shape or the visible
    /// decoration count, and each ring removes itself when its fade ends.
    pub(super) focus_rings: std::rc::Rc<std::cell::RefCell<FocusRingRegistry>>,
    /// The grip's visual state, shared with the content view's press hook.
    feedback: Rc<SlotGripFeedback>,
    /// Whether the shape capability concluded "supported" for this process.
    /// `false` fails closed: the handle layer is never shown and no shape is
    /// installed, so the panel stays click-through (no invisible hit area, no
    /// second presenter).
    handles_enabled: bool,
    /// The shape failure that disabled handles, recorded once per episode.
    /// The last AppKit failure that did not disable handles, kept so a later
    /// reader can tell a failed panel from a merely empty one.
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
            swap_badge: None,
            slot_layer: None,
            slot: None,
            splits: SplitMembers::default(),
            focus_rings: std::rc::Rc::new(std::cell::RefCell::new(FocusRingRegistry::new())),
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

    pub(super) fn effective_handles(&self) -> bool {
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
        // Every ring's geometry was expressed against the old panel frame; a
        // display change retires them instead of drawing one off screen.
        self.clear_focus_rings();
        self.layout_layers();
        let framed = self.framed(&self.presentation);
        self.splits.reposition(self.display_frame, framed);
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
            // Scheme A (`window-drag-redesign` §2.3): veil, outline, badge.
            let veil = presentation::backdrop_fill(spec.paint.background);
            layer.setBackgroundColor(Some(&veil.CGColor()));
            layer.setBorderWidth(spec.paint.border_width);
            layer.setBorderColor(Some(
                &presentation::backdrop_color(spec.paint.border).CGColor(),
            ));
            layer.setHidden(false);
            SwapBadge::resolve(&mut self.swap_badge, *key, spec.paint, &layer, frame.size);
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
        let z = self.effective_layer_z(presentation);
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
        self.install_input_shape()
    }

    /// Present this Space's Split Dividers (ADR-0045).
    ///
    /// `Idle` dividers paint nothing: they keep no layer, so they cannot
    /// insulate a click from the window underneath. `Hover` and `Dragging`
    /// dividers paint one straight strip per reachable run of their line, which
    /// is how the line is kept off every covering window — and only their
    /// reachable pixels join the panel's input shape, so the hot zone of a
    /// divider nobody revealed stays click-through.
    pub(crate) fn present_split_handles(
        &mut self,
        space: SpaceId,
        placements: &[SplitHandlePlacement],
        presentation: &InteractionPresentationSpec,
    ) -> Result<(), String> {
        if !self.effective_handles() {
            // Fail closed: a divider cannot be shaped, so it must not be drawn
            // either — a line that swallows no click would still cover the
            // window it sits on.
            self.clear_split_handles();
            return Ok(());
        }
        let framed = self.framed(presentation);
        self.splits
            .present(&self.root, self.display_frame, space, placements, framed);
        self.install_input_shape()
    }

    /// Drop every Split Divider layer and retract the shape they may own. A
    /// global pause, a Space retirement or a rebuild uses this.
    pub(crate) fn clear_split_handles(&mut self) {
        self.splits.clear();
        let _ = self.install_input_shape();
    }

    /// Install the union of every revealed member's reachable pixels. This is
    /// the Overlay's single shape funnel: the Slot Drag Handle and the Split
    /// Dividers both go through it, so the merged region can never disagree
    /// with the layers drawn above it (ADR-0045 §2).
    ///
    /// An empty union returns the panel to full click-through; a non-empty one
    /// installs it and lets the panel receive only those pixels.
    fn install_input_shape(&mut self) -> Result<(), String> {
        if !self.effective_handles() {
            self.hide_input_shape();
            return Ok(());
        }
        let mut rects = self
            .slot
            .as_ref()
            .filter(|slot| slot.revealed)
            .map(|slot| slot.visible_rects.clone())
            .unwrap_or_default();
        rects.extend(self.splits.input_rects());
        let shape = self.shape_state();
        shape.set_window_frame(self.display_frame);
        let result = shape.set_handles(rects.clone());
        if result.is_err() {
            self.fail_shape();
            return result;
        }
        // Only now may the panel accept clicks: the installed shape is the
        // sole thing keeping every other pixel click-through. A frozen gesture
        // is the exception: the mouse-down set is what Skylight still holds, so
        // the panel must keep receiving the drag even when the fresh union is
        // empty — otherwise the mouse-up lands elsewhere and the gesture never
        // ends.
        let frozen = shape.is_frozen();
        self.window
            .setIgnoresMouseEvents((rects.is_empty() && !frozen) || !self.effective_handles());
        result
    }

    /// The layer order every member draws at: the panel's configured order
    /// raised to whatever the caller asks for, so a member can never undercut
    /// the grip the user's config already set.
    fn effective_layer_z(&self, presentation: &InteractionPresentationSpec) -> f64 {
        self.presentation
            .handle_layer_z
            .max(presentation.handle_layer_z)
    }

    /// `presentation` with this panel's effective layer order applied: the one
    /// spec shape a member is presented with, so the handle and the dividers
    /// cannot derive the order twice.
    fn framed(&self, presentation: &InteractionPresentationSpec) -> InteractionPresentationSpec {
        InteractionPresentationSpec {
            handle_layer_z: self.effective_layer_z(presentation),
            ..*presentation
        }
    }

    /// Retract the shape and go back to full click-through.
    fn hide_input_shape(&mut self) {
        let _ = self.shape_state().set_handles(Vec::new());
        self.window.setIgnoresMouseEvents(true);
    }

    fn hide_slot_handle(&mut self) {
        if let Some(layer) = &self.slot_layer {
            layer.setHidden(true);
        }
        self.slot = None;
        self.feedback.set_revealed(false);
        let _ = self.install_input_shape();
    }

    /// A stale or uninstallable input shape could eat clicks: hide the Slot
    /// Drag Handle and every Split Divider, and make the panel mouse-transparent
    /// for the rest of the episode
    /// (ADR-0043 fail closed, mirroring the Underlay's `fail_handles`).
    ///
    /// The error text lives on the presenter's diagnostics; the overlay only
    /// needs the closed state, so the stored string is a flag.
    pub(crate) fn fail_overlay_shape(&mut self) {
        if let Some(layer) = &self.slot_layer {
            layer.setHidden(true);
        }
        self.fail_shape();
        self.shape_failure = Some("overlay input shape failed".to_string());
    }

    /// Fail closed for the whole panel: no member may keep a shape or a drawn
    /// layer while the capability is off. Split Dividers are dropped as well —
    /// a line that cannot be shaped would swallow no click but would still
    /// cover the window it sits on.
    fn fail_shape(&mut self) {
        self.splits.clear();
        self.hide_input_shape();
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
        // The daemon cancels pointer interactions without a matching mouse
        // up (Space switch, pause, lost display): the pressed color must not
        // stick to a drag that never happened.
        self.feedback.set_pressed(false);
        self.shape_state().release_freeze()?;
        let _ = self.install_input_shape();
        Ok(())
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
}

impl Drop for OverlayWindow {
    fn drop(&mut self) {
        self.window.orderOut(None);
    }
}
