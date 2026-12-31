use crate::slot_grip;
use objc2::rc::Retained;
use objc2_quartz_core::CALayer;
use slat_platform_api::legacy::SlotDragHandlePresentationSpec;
use std::cell::{Cell, RefCell};

///
/// The daemon's reveal verdict is declarative and arrives on presentation
/// passes; the pressed state must land in the frame the click lands, so the
/// content view reports mouse down/up here directly. One mapping consumes
/// both: pressed beats revealed, revealed beats rest.
/// The Slot Drag grip's visual state, shared between the presenter and the
/// content view's press hook (ADR-0043 §3, ticket 03).
pub(super) struct SlotGripFeedback {
    pressed: Cell<bool>,
    revealed: Cell<bool>,
    layer: RefCell<Option<Retained<CALayer>>>,
    spec: RefCell<Option<SlotDragHandlePresentationSpec>>,
}

impl SlotGripFeedback {
    pub(super) fn new() -> Self {
        Self {
            pressed: Cell::new(false),
            revealed: Cell::new(false),
            layer: RefCell::new(None),
            spec: RefCell::new(None),
        }
    }

    /// The layer the feedback recolors, installed when the grip layer is
    /// created and cleared with it.
    pub(super) fn set_layer(&self, layer: Retained<CALayer>, spec: SlotDragHandlePresentationSpec) {
        *self.layer.borrow_mut() = Some(layer);
        *self.spec.borrow_mut() = Some(spec);
    }

    pub(super) fn clear_layer(&self) {
        *self.layer.borrow_mut() = None;
        *self.spec.borrow_mut() = None;
    }

    pub(super) fn set_revealed(&self, revealed: bool) {
        if self.revealed.replace(revealed) != revealed {
            self.apply();
        }
    }

    /// The content view's press hook: pressed on mouse down, not on mouse up.
    pub(super) fn set_pressed(&self, pressed: bool) {
        if self.pressed.replace(pressed) != pressed {
            self.apply();
        }
    }

    /// Recolor the grip: pressed beats revealed, revealed beats rest. An
    /// absent layer (never created, or cleared) is a no-op.
    pub(super) fn apply(&self) {
        let (layer, spec) = {
            let layer = self.layer.borrow();
            let spec = self.spec.borrow();
            match (layer.as_ref(), spec.as_ref()) {
                (Some(layer), Some(spec)) => (layer.clone(), *spec),
                _ => return,
            }
        };
        let state = if self.pressed.get() {
            slot_grip::GripVisualState::Pressed
        } else if self.revealed.get() {
            slot_grip::GripVisualState::Hover
        } else {
            slot_grip::GripVisualState::Rest
        };
        slot_grip::apply_state(&layer, state, &spec);
    }
}
