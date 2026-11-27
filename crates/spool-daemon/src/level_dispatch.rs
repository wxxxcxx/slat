//! Composition-root routing between the BelowNormal band and the Floating
//! overlay.
//!
//! `EngineHost` still calls one `InteractionPresenting` and one
//! `BackdropPresenting`. The two concrete presenters share the same per-Space
//! overlay instance, so this module owns the only handle to it and forwards the
//! unchanged port calls.

use spool_domain::{
    BackdropPresentationSpec, BackdropPresenting, BackdropSurface, InteractionPresenting,
    PointerCursor, SlotDragHandlePlacement, SpaceId, SplitHandlePlacement, route_backdrop_surfaces,
};
use spool_platform::{SystemInteraction, SystemUnderlay};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

pub(crate) type SharedSystemInteraction = Rc<RefCell<SystemInteraction>>;

/// The interaction port half of the shared overlay presenter.
pub(crate) struct SharedInteraction(pub(crate) SharedSystemInteraction);

impl InteractionPresenting for SharedInteraction {
    fn update_slot_drag_handle(&mut self, placement: Option<SlotDragHandlePlacement>) {
        self.0.borrow_mut().update_slot_drag_handle(placement);
    }

    fn update_slot_drag_handle_for_space(
        &mut self,
        space: SpaceId,
        placement: Option<SlotDragHandlePlacement>,
    ) {
        self.0
            .borrow_mut()
            .update_slot_drag_handle_for_space(space, placement);
    }

    fn update_split_handles(&mut self, placements: &[SplitHandlePlacement]) {
        self.0.borrow_mut().update_split_handles(placements);
    }

    fn update_split_handles_for_space(
        &mut self,
        space: SpaceId,
        placements: &[SplitHandlePlacement],
    ) {
        self.0
            .borrow_mut()
            .update_split_handles_for_space(space, placements);
    }

    fn clear_interaction_presentation(&mut self) {
        self.0.borrow_mut().clear_interaction_presentation();
    }

    fn retain_split_handle_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        self.0.borrow_mut().retain_split_handle_spaces(spaces);
    }

    fn set_cursor(&mut self, cursor: PointerCursor) {
        self.0.borrow_mut().set_cursor(cursor);
    }
}

/// The backdrop port: BelowNormal surfaces go to the band adapter, Floating
/// surfaces to the shared overlay. The daemon never learns about the split.
pub(crate) struct LevelDispatchBackdrop {
    band: SystemUnderlay,
    overlay: SharedSystemInteraction,
    presentation: BackdropPresentationSpec,
}

impl LevelDispatchBackdrop {
    pub(crate) fn new(
        band: SystemUnderlay,
        overlay: SharedSystemInteraction,
        presentation: BackdropPresentationSpec,
    ) -> Self {
        Self {
            band,
            overlay,
            presentation,
        }
    }
}

impl BackdropPresenting for LevelDispatchBackdrop {
    fn present(&mut self, space: Option<SpaceId>, surfaces: &[BackdropSurface]) {
        let routing = route_backdrop_surfaces(&self.presentation, surfaces);
        self.band.present(space, &routing.band);
        self.overlay
            .borrow_mut()
            .present_overlay_surfaces(space, &routing.overlay);
    }

    fn retain_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        self.band.retain_spaces(spaces);
    }
}
