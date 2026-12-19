use super::facts::{OverlayLayerFacts, OverlayPanelFacts, OverlayPanelWindowFacts};
use super::panel::place_layer;
use super::window::{OverlayWindow, slot_handle_facts};
use crate::slot_grip;
use spool_domain::SpaceId;

/// The Overlay's read-only half: where its layers sit, and what it reports.
///
/// These live beside `window.rs` rather than inside it because both are pure
/// reads over the window's members — the same moves the window already makes
/// for its presenters. Splitting them out is what keeps `window.rs` inside the
/// production line budget without dropping a single fact from `panel_facts`.
impl OverlayWindow {
    /// Idle-state facts for this panel. `visible_layer_count` counts the
    /// decorations the panel is actually drawing right now; the input shape is
    /// reported empty unless a revealed member owns clicks right now. In-flight
    /// focus rings are counted by `active_focus_ring_count` instead.
    pub(crate) fn panel_facts(&self, space: SpaceId) -> OverlayPanelFacts {
        let layer_revealed = self
            .slot_layer
            .as_ref()
            .is_some_and(|layer| !layer.isHidden());
        let shape_rects = self.input_shape_rects();
        let slot_handle = self.slot.as_ref().map(|placement| {
            let input_rects = if self.effective_handles() && placement.revealed {
                placement.visible_rects.clone()
            } else {
                Vec::new()
            };
            slot_handle_facts(
                placement,
                self.effective_handles(),
                layer_revealed,
                input_rects,
            )
        });
        // The merged shape is the panel's own truth: a divider-only reveal
        // still installs a shape, so the facts must not derive it from the
        // Slot Drag Handle alone (ADR-0045 §2).
        let split_dividers = self.splits.facts();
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
            split_dividers,
            shape_rects,
            // Rings are transient, pure-drawing members: they are never part of
            // `visible_layer_count` (ADR-0038 §2) and are reported separately.
            self.active_focus_ring_count(),
        )
    }

    /// Re-place every drawn layer after a frame, display or Space change.
    pub(crate) fn layout_layers(&mut self) {
        for decoration in self.decorations.values() {
            let frame = self.layer_frame(decoration.rect);
            place_layer(&decoration.layer, frame);
        }
        self.place_slot_handle();
    }

    /// Position the resident Slot Drag Handle layer inside the panel's layer
    /// coordinate space. The engine rectangle is global top-left; the layer
    /// frame is the panel's bottom-left origin (the same funnel every member
    /// uses).
    pub(super) fn place_slot_handle(&self) {
        if let (Some(layer), Some(placement)) = (&self.slot_layer, &self.slot) {
            let frame = self.layer_frame(placement.handle_rect);
            place_layer(layer, frame);
            slot_grip::fit_rendered_size(
                layer,
                &self.presentation.slot_drag_handle,
                frame.size.width,
                frame.size.height,
            );
        }
    }

    /// The one engine-rectangle → layer-frame conversion this panel uses. It
    /// delegates to `panel::engine_layer_frame`, so a decoration, the Slot
    /// Drag Handle and a divider strip can never disagree about the origin.
    pub(super) fn layer_frame(&self, engine_rect: spool_domain::Rect) -> objc2_foundation::NSRect {
        super::panel::engine_layer_frame(engine_rect, self.display_frame)
    }
}
