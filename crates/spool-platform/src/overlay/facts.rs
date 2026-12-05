use crate::cg;
use spool_domain::{BackdropState, BackdropSurfaceKey, Rect, SpaceId, WindowId};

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
    /// Whether the handle's own layer is drawn right now. False at rest: the
    /// layer hides until the reveal verdict arrives, so an idle Space shows no
    /// grip at all (ticket 142, D2).
    pub layer_visible: bool,
    /// Whether the layer is visible (the daemon's reveal verdict).
    pub revealed: bool,
    /// The rectangles installed as the input shape while revealed, in
    /// window-local top-left points. Empty while hidden.
    pub input_shape_rects: Vec<Rect>,
}

/// Whether the resident handle layer may draw at all (ADR-0043 §3, ticket
/// 142 D2). All three must hold: the input-shape capability is on, the daemon
/// revealed the placement, and at least one uncovered pixel exists. A grip
/// that draws without a reveal is a visible element the user cannot act on,
/// so nothing draws at rest.
pub(crate) const fn slot_handle_layer_visible(
    handles_enabled: bool,
    revealed: bool,
    visible_rects: &[Rect],
) -> bool {
    handles_enabled && revealed && !visible_rects.is_empty()
}

/// Idle-state facts for one resident Overlay panel.
///
/// The invariant is stated in ADR-0038 §2 and narrowed by ADR-0043, ticket 03
/// and ticket 142: with no gesture the Overlay draws nothing at all — no
/// resting grip, no input shape, zero visible layers. These facts make that
/// checkable from the presenter rather than from a screenshot:
/// `visible_layer_count` is the number of decorations whose `hidden` is false,
/// `slot_handle.layer_visible` covers the handle's own layer, and
/// `input_shape_rects` is non-empty only while the Slot Drag Handle is
/// revealed.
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
                    cg::window_by_id(WindowId(window.number as u32))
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
