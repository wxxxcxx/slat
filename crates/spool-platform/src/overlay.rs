//! The transient feedback overlay for one Space.
//!
//! One borderless non-activating panel covers the Space's owner display. It
//! carries pure-drawing, transient feedback (drag outlines and the split
//! resize highlight) plus the Slot Drag Handle (ADR-0043, ticket 02): the
//! handle is a resident layer the daemon's reveal state machine shows and
//! hides, and while it is revealed the panel installs the private input shape
//! over the handle's visible rectangles — every other pixel, and every pixel
//! while the handle is hidden, passes through to the application below.
//! Split Handles and the resident bands stay in the Underlay panel
//! (ADR-0038); `overlay::place_layer` and `SpaceAffinity` stay here because
//! both presenters share the same geometry funnel and Space-binding rules.
//!
//! Decorations track the pointer, so every layer frame is written through
//! `place_layer`, which disables Core Animation's implicit animation. A bare
//! `setFrame` would make each outline trail the pointer by a quarter second
//! instead of landing in the current frame.

use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{NSBackingStoreType, NSColor, NSPanel, NSWindowStyleMask};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CALayer, CATransaction};
use spool_domain::{
    BackdropOverlayPaint, BackdropPresentationSpec, BackdropState, BackdropSurface,
    BackdropSurfaceKey, DisplayAndSpaceReading, DisplayInfo, InteractionPresentationSpec, Rect,
    SlotDragHandlePlacement, SlotDragHandlePresentationSpec, SpaceId, WindowId,
};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::interaction_input::{InteractionContentView, ShapeState};

/// A per-Space window's Space affinity is fixed by the Space that is frontmost
/// the first time it orders in; ordering the same window in again never
/// rebinds it (ADR-0024). This state machine makes that moment deliberate:
///
/// * a window orders in only while its own Space is positively visible;
/// * a window the WindowServer reports on another Space is hidden and rebuilt,
///   never reused;
/// * a Space that disappears and reappears starts a fresh binding round.
#[derive(Debug, Default)]
pub(crate) struct SpaceAffinity {
    ordered_in: bool,
    ordered_at: Option<Instant>,
    awaiting_check: bool,
    last_check: Option<Instant>,
    last_visible: Option<bool>,
    consecutive_failures: u32,
    abandoned: bool,
    abandoned_at: Option<Instant>,
}

/// Enough time for the WindowServer to commit an order-in before its Space
/// membership is read back.
const AFFINITY_SETTLE: Duration = Duration::from_millis(250);
/// A second read is attempted at most this often after an unreadable one.
const AFFINITY_RETRY: Duration = Duration::from_millis(500);
/// Consecutive misbound rebuilds before a surface stays hidden.
const MAX_AFFINITY_FAILURES: u32 = 3;
/// An abandoned surface gets one new binding attempt this often, so a Space
/// whose visibility flip was never observed still heals.
const AFFINITY_ABANDON_RETRY: Duration = Duration::from_secs(10);

/// What a deferred affinity read concluded for one window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AffinityVerdict {
    /// The WindowServer confirms the window sits on its target Space.
    Bound,
    /// The window is on another Space: destroy it and present it again.
    Misbound,
    /// Too many rebuilds; leave the surface hidden until the Space flips or
    /// the abandon retry interval elapses.
    Abandoned,
}

impl SpaceAffinity {
    pub(crate) const fn is_abandoned(&self) -> bool {
        self.abandoned
    }

    /// Record the target Space's current visibility. A hidden→visible flip
    /// starts a fresh binding round for an abandoned surface immediately.
    pub(crate) fn observe(&mut self, visible: Option<bool>) {
        let Some(visible) = visible else {
            return;
        };
        if visible && self.last_visible == Some(false) {
            self.consecutive_failures = 0;
            self.abandoned = false;
            self.abandoned_at = None;
        }
        self.last_visible = Some(visible);
    }

    /// An abandoned surface may make one new binding attempt.
    pub(crate) fn abandon_retry_due(&self, now: Instant) -> bool {
        self.abandoned
            && self
                .abandoned_at
                .is_some_and(|at| now.saturating_duration_since(at) >= AFFINITY_ABANDON_RETRY)
    }

    /// The window may order in now: its own Space is visible, it is not
    /// ordered in yet, and no earlier binding round was abandoned (or the
    /// retry interval has elapsed).
    pub(crate) fn may_order_in(&self, visible: Option<bool>, now: Instant) -> bool {
        matches!(visible, Some(true))
            && !self.ordered_in
            && (!self.abandoned || self.abandon_retry_due(now))
    }

    /// The window must leave the screen: its own Space is not visible.
    pub(crate) fn must_order_out(&self, visible: Option<bool>) -> bool {
        matches!(visible, Some(false)) && self.ordered_in
    }

    pub(crate) fn mark_ordered_in(&mut self, now: Instant) {
        self.ordered_in = true;
        self.ordered_at = Some(now);
        self.awaiting_check = true;
        self.last_check = None;
    }

    pub(crate) fn mark_ordered_out(&mut self) {
        self.ordered_in = false;
        self.ordered_at = None;
        self.awaiting_check = false;
        self.last_check = None;
    }

    /// A deferred read of the window's actual Space membership is due.
    pub(crate) fn should_check(&mut self, now: Instant) -> bool {
        if !self.awaiting_check || !self.ordered_in {
            return false;
        }
        let Some(ordered_at) = self.ordered_at else {
            return false;
        };
        if now.saturating_duration_since(ordered_at) < AFFINITY_SETTLE {
            return false;
        }
        if self
            .last_check
            .is_some_and(|last| now.saturating_duration_since(last) < AFFINITY_RETRY)
        {
            return false;
        }
        self.last_check = Some(now);
        true
    }

    pub(crate) fn resolve(&mut self, bound: bool, now: Instant) -> AffinityVerdict {
        self.awaiting_check = false;
        if bound {
            self.consecutive_failures = 0;
            self.abandoned = false;
            self.abandoned_at = None;
            return AffinityVerdict::Bound;
        }
        self.consecutive_failures += 1;
        if self.consecutive_failures >= MAX_AFFINITY_FAILURES {
            self.abandoned = true;
            self.abandoned_at = Some(now);
            return AffinityVerdict::Abandoned;
        }
        AffinityVerdict::Misbound
    }
}

/// The Spaces some display currently shows. `None` means the inventory could
/// not be read: callers may keep existing windows but must never create a new
/// Space binding from it.
pub(crate) fn visible_spaces() -> Option<BTreeSet<SpaceId>> {
    super::system_desktop::SystemDesktop::new()
        .displays()
        .ok()
        .as_deref()
        .and_then(visible_space_set)
}

/// An inventory in which no display reports a current Space is unreadable, not
/// "every Space is hidden": the SkyLight half can fail while AppKit's screen
/// inventory still succeeds.
pub(crate) fn visible_space_set(displays: &[DisplayInfo]) -> Option<BTreeSet<SpaceId>> {
    let spaces: BTreeSet<SpaceId> = displays
        .iter()
        .filter_map(|display| display.current_space)
        .collect();
    (!spaces.is_empty()).then_some(spaces)
}

/// The Spaces the WindowServer reports for one Spool-owned window. `None` when
/// the read failed or reported nothing, so callers never rebuild on doubt.
pub(crate) fn window_spaces(window_number: isize) -> Option<Vec<SpaceId>> {
    let number = u32::try_from(window_number)
        .ok()
        .filter(|number| *number > 0)?;
    super::skylight::spaces_for_window(WindowId(number))
        .ok()
        .filter(|spaces| !spaces.is_empty())
}

/// The Slot Drag grip's visual state, shared between the presenter and the
/// content view's press hook (ADR-0043 §3, ticket 03).
///
/// The daemon's reveal verdict is declarative and arrives on presentation
/// passes; the pressed state must land in the frame the click lands, so the
/// content view reports mouse down/up here directly. One mapping consumes
/// both: pressed beats revealed, revealed beats rest.
struct SlotGripFeedback {
    pressed: Cell<bool>,
    revealed: Cell<bool>,
    layer: RefCell<Option<Retained<CALayer>>>,
    spec: RefCell<Option<SlotDragHandlePresentationSpec>>,
}

impl SlotGripFeedback {
    fn new() -> Self {
        Self {
            pressed: Cell::new(false),
            revealed: Cell::new(false),
            layer: RefCell::new(None),
            spec: RefCell::new(None),
        }
    }

    /// The layer the feedback recolors, installed when the grip layer is
    /// created and cleared with it.
    fn set_layer(&self, layer: Retained<CALayer>, spec: SlotDragHandlePresentationSpec) {
        *self.layer.borrow_mut() = Some(layer);
        *self.spec.borrow_mut() = Some(spec);
    }

    fn clear_layer(&self) {
        *self.layer.borrow_mut() = None;
        *self.spec.borrow_mut() = None;
    }

    fn set_revealed(&self, revealed: bool) {
        if self.revealed.replace(revealed) != revealed {
            self.apply();
        }
    }

    /// The content view's press hook: pressed on mouse down, not on mouse up.
    fn set_pressed(&self, pressed: bool) {
        if self.pressed.replace(pressed) != pressed {
            self.apply();
        }
    }

    /// Recolor the grip: pressed beats revealed, revealed beats rest. An
    /// absent layer (never created, or cleared) is a no-op.
    fn apply(&self) {
        let (layer, spec) = {
            let layer = self.layer.borrow();
            let spec = self.spec.borrow();
            match (layer.as_ref(), spec.as_ref()) {
                (Some(layer), Some(spec)) => (layer.clone(), *spec),
                _ => return,
            }
        };
        let state = if self.pressed.get() {
            super::slot_grip::GripVisualState::Pressed
        } else if self.revealed.get() {
            super::slot_grip::GripVisualState::Hover
        } else {
            super::slot_grip::GripVisualState::Rest
        };
        super::slot_grip::apply_state(&layer, state, &spec);
    }
}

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

/// One decoration layer the overlay currently draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverlayLayerFacts {
    pub key: BackdropSurfaceKey,
    pub state: BackdropState,
    /// Engine-space rectangle the layer covers.
    pub rect: Rect,
    /// `None` when the layer is drawn but hidden.
    pub hidden: bool,
}

/// The resident Slot Drag Handle's reveal facts for one Overlay panel
/// (ADR-0043, ticket 02). `None` when the panel currently has no handle
/// placement: the idle invariant then reads as it did before the handle
/// moved onto the Overlay.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlaySlotHandleFacts {
    /// Engine-space rectangle the handle's layer covers.
    pub rect: Rect,
    /// Whether the layer is visible (the daemon's reveal verdict).
    pub revealed: bool,
    /// The rectangles installed as the input shape while revealed, in
    /// window-local top-left points. Empty while hidden.
    pub input_shape_rects: Vec<Rect>,
}

/// Idle-state facts for one resident Overlay panel.
///
/// The invariant is stated in ADR-0038 §2 and narrowed by ADR-0043 and
/// ticket 03: with no gesture the Overlay's only possible visible layer is
/// the resting grip — translucent dots over an empty input shape — and with
/// no placement at all it has zero visible layers. These facts make that
/// checkable from the presenter rather than from a screenshot:
/// `visible_layer_count` is the number whose `hidden` is false and
/// `input_shape_rects` is non-empty only while the Slot Drag Handle is
/// revealed (the resting grip is visible but inert).
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayPanelFacts {
    pub space: SpaceId,
    pub window_number: isize,
    pub frame: Rect,
    pub level: isize,
    pub is_visible: bool,
    /// True while no input shape is installed (idle, hidden handle); false
    /// only while a revealed handle accepts clicks on its own pixels.
    pub ignores_mouse_events: bool,
    /// Every decoration layer the panel owns, drawn or hidden.
    pub layers: Vec<OverlayLayerFacts>,
    /// Decorations with `hidden == false`. Zero at idle.
    pub visible_layer_count: usize,
    /// The installed input shape. Empty at idle; the revealed handle's visible
    /// rectangles otherwise.
    pub input_shape_rects: Vec<Rect>,
    /// The resident Slot Drag Handle's reveal facts, or `None` when this panel
    /// currently holds no handle placement.
    pub slot_handle: Option<OverlaySlotHandleFacts>,
    pub windowserver_is_onscreen: Option<bool>,
}

impl OverlayPanelFacts {
    /// Assemble the facts from raw panel data. Pure, so a deterministic test
    /// can build the same shape without AppKit.
    pub(crate) fn from_parts(
        window: OverlayPanelWindowFacts,
        layers: Vec<OverlayLayerFacts>,
        slot_handle: Option<OverlaySlotHandleFacts>,
    ) -> Self {
        Self {
            space: window.space,
            window_number: window.number,
            frame: window.frame,
            level: window.level,
            is_visible: window.is_visible,
            ignores_mouse_events: window.ignores_mouse_events,
            visible_layer_count: layers.iter().filter(|layer| !layer.hidden).count(),
            layers,
            input_shape_rects: slot_handle
                .as_ref()
                .map(|handle| handle.input_shape_rects.clone())
                .unwrap_or_default(),
            slot_handle,
            windowserver_is_onscreen: (window.number > 0)
                .then(|| {
                    super::cg::window_by_id(WindowId(window.number as u32))
                        .ok()
                        .flatten()
                        .map(|window| window.is_on_screen)
                })
                .flatten(),
        }
    }
}

/// The raw window-level inputs `OverlayPanelFacts::from_parts` reads.
pub(crate) struct OverlayPanelWindowFacts {
    pub space: SpaceId,
    pub number: isize,
    pub frame: Rect,
    pub level: isize,
    pub is_visible: bool,
    pub ignores_mouse_events: bool,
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
            super::presentation::window_level(presentation.handle_window_level),
        );
        window.setCollectionBehavior(super::presentation::behavior(
            presentation.collection_behavior,
        ));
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
        window.setFrame_display(super::appkit::engine_rect_to_appkit(display_frame), false);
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
            .setFrame_display(super::appkit::engine_rect_to_appkit(display_frame), true);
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

struct DecorationLayer {
    layer: Retained<CALayer>,
    state: BackdropState,
    rect: Rect,
}

/// One transient decoration resolved from a surface: the outline paint, the
/// engine-space rectangle and its corner radius.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DecorationSpec {
    pub(crate) state: BackdropState,
    pub(crate) rect: Rect,
    pub(crate) corner_radius: f64,
    pub(crate) paint: BackdropOverlayPaint,
}

/// The decorations one presentation should draw, keyed by surface.
///
/// Pure, so "no surfaces means no Overlay layer" is a deterministic fact rather
/// than an AppKit observation. Band-only states (focus, split resize, the
/// maximized border) resolve to nothing: they belong to the Underlay. Drag
/// states resolve to their outline.
pub(crate) fn overlay_decorations(
    presentation: &BackdropPresentationSpec,
    surfaces: &[BackdropSurface],
) -> BTreeMap<BackdropSurfaceKey, DecorationSpec> {
    let mut plan = BTreeMap::new();
    for surface in surfaces {
        let Some(paint) = presentation.overlay_paint(surface.state) else {
            continue;
        };
        plan.insert(
            surface.key,
            DecorationSpec {
                state: surface.state,
                rect: surface.rect,
                corner_radius: surface.corner_radius,
                paint,
            },
        );
    }
    plan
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
                &super::presentation::backdrop_color(spec.paint.border).CGColor(),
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
    /// installed. `Some(placement)` draws the grip from the rest state on
    /// (ADR-0043 §3): the dots stay visible in the rest color before the
    /// reveal verdict, brighten to hover while revealed, and flash pressed
    /// from the content view's mouse down. The layer still hides whenever
    /// every pixel of the hit rect is covered (empty visible rects) or the
    /// input-shape capability is off — dots must never draw over a covering
    /// window.
    ///
    /// While revealed the installed shape is the placement's visible
    /// rectangles — the pixels no other window covers — so a click on a
    /// covered pixel reaches the covering window, never Spool (ADR-0043 §4).
    /// Every other pixel of the full-screen panel passes through, and while
    /// the handle only rests, the panel stays fully click-through.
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
        let visible = self.effective_handles() && !placement.visible_rects.is_empty();
        let layer = match &self.slot_layer {
            Some(layer) => Retained::clone(layer),
            None => {
                let spec = presentation.slot_drag_handle;
                let layer = super::slot_grip::slot_grip_layer(&spec, z);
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
        let slot_handle = self.slot.as_ref().map(|placement| OverlaySlotHandleFacts {
            rect: placement.handle_rect,
            revealed: self.effective_handles() && placement.revealed && layer_revealed,
            input_shape_rects: self.input_shape_rects(),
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
            let rect = super::input_shape::appkit_layer_rect(
                super::input_shape::window_local_rect(placement.handle_rect, self.display_frame),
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

/// Theoretical backing-store size of one full-screen overlay surface.
///
/// 1470x956 at 2x is about 21 MiB, 3008x1692 at 2x (6K) about 78 MiB. The
/// resident model costs that much per Space, so the number is reported next to
/// the process footprint instead of being estimated after the fact.
fn estimated_surface_bytes(frame: Rect, backing_scale: f64) -> u64 {
    let width = (frame.size.width * backing_scale).max(0.0);
    let height = (frame.size.height * backing_scale).max(0.0);
    (width * height * 4.0) as u64
}

/// Run a layer mutation with Core Animation's implicit animation turned off.
///
/// A bare `CALayer` geometry write picks up an implicit action (roughly 0.25s)
/// as soon as the layer is in a window's layer tree, which is what made the
/// Split Handle trail the pointer once it moved from its own window onto this
/// overlay. `CATransaction::begin` pushes a fresh transaction, so nesting is
/// safe and an outer scope never inherits the flag.
///
/// Only geometry belongs here. Visual-only changes (fill color, border, hiding)
/// may keep their implicit animation.
pub(crate) fn without_implicit_animations<T>(body: impl FnOnce() -> T) -> T {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    let value = body();
    CATransaction::commit();
    value
}

/// The single funnel for layer geometry.
///
/// Every handle pill, resize outline and layout pass writes its frame through
/// here; the source guard in `tests` fails on any other `setFrame` / `setBounds`
/// / `setPosition` write in this module, because one stray write is enough to
/// bring the trailing-handle bug back.
pub(crate) fn place_layer(layer: &CALayer, frame: NSRect) {
    without_implicit_animations(|| layer.setFrame(frame));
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

#[cfg(test)]
mod tests {
    use super::{AffinityVerdict, SpaceAffinity, overlay_decorations, without_implicit_animations};
    use spool_domain::{
        BackdropPresentationSpec, BackdropState, BackdropSurface, BackdropSurfaceKey, Rect,
        WindowId,
    };
    use std::time::{Duration, Instant};

    /// Long enough for the deferred affinity read to be due.
    const SETTLED: Duration = Duration::from_secs(1);

    fn surface(key: BackdropSurfaceKey, state: BackdropState) -> BackdropSurface {
        BackdropSurface {
            key,
            state,
            rect: Rect::new(10.0, 20.0, 100.0, 50.0),
            corner_radius: 12.0,
        }
    }

    /// The idle invariant as data: with no surfaces there is nothing to draw,
    /// so a resident Overlay panel owns zero decoration layers.
    #[test]
    fn no_surfaces_means_no_overlay_layers() {
        let presentation = BackdropPresentationSpec::default();
        assert!(overlay_decorations(&presentation, &[]).is_empty());
    }

    /// The focus band, the split resize highlight and the maximized border are
    /// resident members of the Underlay (ADR-0038 §2/§6). Presenting them to the
    /// Overlay must not produce a single decoration, or the "zero visible
    /// layers at rest" invariant could not hold while a focus band is on screen.
    #[test]
    fn resident_band_states_never_reach_the_overlay() {
        let presentation = BackdropPresentationSpec::default();
        let surfaces = [
            surface(
                BackdropSurfaceKey::Window(WindowId(1)),
                BackdropState::Focus,
            ),
            surface(BackdropSurfaceKey::SplitResize, BackdropState::SplitResize),
            surface(
                BackdropSurfaceKey::Window(WindowId(2)),
                BackdropState::Maximized,
            ),
        ];
        let plan = overlay_decorations(&presentation, &surfaces);
        assert!(
            plan.is_empty(),
            "resident members must not draw on the transient Overlay: {plan:?}"
        );
    }

    /// A gesture is the only thing the Overlay draws, and it stops drawing the
    /// moment the gesture's surfaces are gone.
    #[test]
    fn drag_states_draw_an_outline_and_their_removal_leaves_none() {
        let presentation = BackdropPresentationSpec::default();
        let key = BackdropSurfaceKey::Window(WindowId(3));
        let dragging = [surface(key, BackdropState::DragTarget)];
        let plan = overlay_decorations(&presentation, &dragging);
        let spec = plan.get(&key).expect("a drag target draws its outline");
        assert_eq!(spec.state, BackdropState::DragTarget);
        assert_eq!(spec.rect, Rect::new(10.0, 20.0, 100.0, 50.0));
        assert!(spec.paint.border_width > 0.0);

        let after = overlay_decorations(&presentation, &[]);
        assert!(after.is_empty(), "the gesture ended; nothing is left");
    }

    #[test]
    fn a_window_orders_in_only_while_its_own_space_is_visible() {
        let now = Instant::now();
        let mut affinity = SpaceAffinity::default();
        assert!(
            !affinity.may_order_in(None, now),
            "unreadable is not visible"
        );
        assert!(!affinity.may_order_in(Some(false), now));
        assert!(affinity.may_order_in(Some(true), now));

        affinity.mark_ordered_in(now);
        assert!(
            !affinity.may_order_in(Some(true), now),
            "an ordered-in window is not ordered in twice"
        );
    }

    #[test]
    fn a_window_whose_space_is_hidden_is_ordered_out() {
        let mut affinity = SpaceAffinity::default();
        affinity.mark_ordered_in(Instant::now());
        assert!(affinity.must_order_out(Some(false)));
        assert!(!affinity.must_order_out(Some(true)));
        assert!(!affinity.must_order_out(None));
        affinity.mark_ordered_out();
        assert!(!affinity.must_order_out(Some(false)));
    }

    #[test]
    fn a_settled_order_in_is_checked_once_and_a_space_flip_resets_it() {
        let mut affinity = SpaceAffinity::default();
        // Never checked before an order-in.
        assert!(!affinity.should_check(Instant::now()));
        let ordered_at = Instant::now();
        affinity.mark_ordered_in(ordered_at);
        assert!(
            !affinity.should_check(ordered_at),
            "settle time not elapsed"
        );
        assert!(affinity.should_check(ordered_at + SETTLED));
        assert_eq!(
            affinity.resolve(true, ordered_at + SETTLED),
            AffinityVerdict::Bound
        );
        assert!(
            !affinity.should_check(ordered_at + SETTLED * 4),
            "a confirmed binding is not read again"
        );
    }

    #[test]
    fn a_misbound_window_is_rebuilt_and_three_failures_abandon_it() {
        let mut affinity = SpaceAffinity::default();
        let now = Instant::now();
        affinity.mark_ordered_in(now);
        assert_eq!(affinity.resolve(false, now), AffinityVerdict::Misbound);
        assert!(!affinity.is_abandoned());

        affinity.mark_ordered_in(now);
        assert_eq!(affinity.resolve(false, now), AffinityVerdict::Misbound);
        affinity.mark_ordered_in(now);
        assert_eq!(affinity.resolve(false, now), AffinityVerdict::Abandoned);
        affinity.mark_ordered_out();
        assert!(affinity.is_abandoned());
        assert!(
            !affinity.may_order_in(Some(true), now),
            "an abandoned surface stays hidden while its Space stays visible"
        );
        assert!(
            affinity.may_order_in(Some(true), now + SETTLED * 20),
            "an abandoned surface still retries after the retry interval"
        );

        // A visibility flip clears the round immediately.
        affinity.observe(Some(false));
        affinity.observe(Some(true));
        assert!(!affinity.is_abandoned());
        assert!(affinity.may_order_in(Some(true), now));
    }

    #[test]
    fn an_unreadable_visibility_read_never_starts_or_stops_a_binding() {
        let now = Instant::now();
        let mut affinity = SpaceAffinity::default();
        affinity.observe(None);
        assert!(!affinity.may_order_in(None, now));
        assert!(!affinity.must_order_out(None));
        affinity.mark_ordered_in(Instant::now());
        assert!(!affinity.must_order_out(None));
    }

    #[test]
    fn surface_estimates_match_the_research_values() {
        let laptop = super::estimated_surface_bytes(Rect::new(0.0, 0.0, 1470.0, 956.0), 2.0);
        assert_eq!(laptop, 22_485_120);
        assert!((laptop as f64 / (1024.0 * 1024.0) - 21.44).abs() < 0.01);
        let six_k = super::estimated_surface_bytes(Rect::new(0.0, 0.0, 3008.0, 1692.0), 2.0);
        assert!((six_k as f64 / (1024.0 * 1024.0) - 77.7).abs() < 0.1);
    }

    #[test]
    fn without_implicit_animations_disables_actions_for_its_body_only() {
        let observed = without_implicit_animations(|| {
            let outer = objc2_quartz_core::CATransaction::disableActions();
            let nested =
                without_implicit_animations(objc2_quartz_core::CATransaction::disableActions);
            (outer, nested)
        });
        assert!(observed.0, "the body must run with actions disabled");
        assert!(observed.1, "a nested scope must disable actions as well");
        assert_eq!(
            without_implicit_animations(|| 7),
            7,
            "the scope must return the body's value"
        );
    }

    /// Core Animation's implicit animation is not reachable from a
    /// deterministic test, so the rule is enforced structurally instead: no
    /// production line in this module may write layer geometry outside
    /// `place_layer`. A new handle or decoration that calls `setFrame`
    /// directly would start trailing the pointer again.
    #[test]
    fn every_layer_geometry_write_goes_through_the_funnel() {
        let source = include_str!("overlay.rs");
        let production = source
            .split("#[cfg(test)]")
            .next()
            .expect("the module has a production part");
        let needles = [".setFrame(", ".setBounds(", ".setPosition("];
        let mut unexplained = Vec::new();
        for (index, line) in production.lines().enumerate() {
            if !needles.iter().any(|needle| line.contains(needle)) {
                continue;
            }
            // The funnel is the one allowed layer write; `content` is an
            // NSView, whose own frame is not implicitly animated (its layer is
            // `root`, moved through the funnel).
            let allowed =
                line.contains("layer.setFrame(frame)") || line.contains("content.setFrame(");
            if !allowed {
                unexplained.push(format!("{}: {}", index + 1, line.trim()));
            }
        }
        assert!(
            unexplained.is_empty(),
            "layer geometry must go through `place_layer` so it lands in the \
             current frame instead of animating; raw writes found: {unexplained:?}"
        );
    }

    /// The Overlay installs the private input shape only through the Slot
    /// Handle's reveal path, and only over the handle's visible rectangles
    /// (ADR-0043 §4). This guard is structural: the raw SkyLight call stays
    /// behind `input_shape`'s wrappers, every install goes through
    /// `ShapeState`, and the panel is created mouse-transparent so a shape
    /// that never arrives cannot eat clicks.
    #[test]
    fn the_overlay_installs_a_shape_only_through_the_slot_handle_path() {
        let production = include_str!("overlay.rs")
            .split("#[cfg(test)]")
            .next()
            .expect("the module has a production part");
        for needle in [
            "input_shape::apply",
            "apply_to_window",
            "set_window_event_shape",
            "SLSSetWindowEventShape",
        ] {
            assert!(
                !production.contains(needle),
                "the Overlay must reach the private shape only through `ShapeState`; \
                 found `{needle}`"
            );
        }
        assert!(
            production.contains("window.setIgnoresMouseEvents(true)"),
            "the Overlay panel must be mouse-transparent at creation"
        );
        // Every install and every uninstall flows through one funnel, so the
        // fail-closed path and the reveal path cannot drift apart. The
        // `interaction_panel` helper's own `setIgnoresMouseEvents(false)` is
        // the pre-creation default; `OverlayWindow::new_with_handles` sets
        // `true` before the panel can receive events.
        assert!(
            production.matches("set_handles(").count() == 2
                && production.matches("setIgnoresMouseEvents(false)").count() == 2
                && production.matches("setIgnoresMouseEvents(true)").count() == 2,
            "shape installs must stay inside install_slot_handle_shape / \
             hide_slot_handle_shape"
        );
    }
}
