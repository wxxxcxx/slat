//! Composition-root routing between the Underlay panel and the Floating
//! Overlay.
//!
//! `EngineHost` still calls one `InteractionPresenting` and one
//! `BackdropPresenting`. Both ports now resolve to the Underlay panel for
//! resident members (bands, the Slot Drag Handle and every Split Handle); the
//! Floating overlay keeps only transient feedback (drag outlines, the
//! maximized border, the split resize highlight) and contributes no handles
//! and no input shape (ADR-0038). This module owns the only handle to the
//! shared presenters and forwards the unchanged port calls.

use spool_domain::{
    BackdropPresentationSpec, BackdropPresenting, BackdropSurface, InteractionPresenting,
    PointerCursor, SlotDragHandlePlacement, SpaceId, SplitHandlePlacement, route_backdrop_surfaces,
};
use spool_platform::{SystemInteraction, SystemUnderlay};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

pub(crate) type SharedUnderlay = Rc<RefCell<SystemUnderlay>>;
pub(crate) type SharedSystemInteraction = Rc<RefCell<SystemInteraction>>;

/// The interaction port half: resident handles live in the Underlay, the
/// cursor and transient overlays in the Floating presenter.
pub(crate) struct SharedInteraction {
    pub(crate) underlay: SharedUnderlay,
    pub(crate) overlay: SharedSystemInteraction,
}

impl SharedInteraction {
    pub(crate) fn new(underlay: SharedUnderlay, overlay: SharedSystemInteraction) -> Self {
        Self { underlay, overlay }
    }
}

impl InteractionPresenting for SharedInteraction {
    fn update_slot_drag_handle(&mut self, placement: Option<SlotDragHandlePlacement>) {
        self.underlay
            .borrow_mut()
            .update_slot_drag_handle(placement);
    }

    fn update_slot_drag_handle_for_space(
        &mut self,
        space: SpaceId,
        placement: Option<SlotDragHandlePlacement>,
    ) {
        self.underlay
            .borrow_mut()
            .update_slot_drag_handle_for_space(space, placement);
    }

    fn update_split_handles(&mut self, placements: &[SplitHandlePlacement]) {
        // The Space-less entry cannot name a resident panel; the daemon always
        // calls the per-Space method.
        self.overlay
            .borrow_mut()
            .report_legacy_split_update(placements.len());
    }

    fn update_split_handles_for_space(
        &mut self,
        space: SpaceId,
        placements: &[SplitHandlePlacement],
    ) {
        self.underlay
            .borrow_mut()
            .update_split_handles_for_space(space, placements);
    }

    fn clear_interaction_presentation(&mut self) {
        // Global pause keeps every panel and overlay resident; only the layers
        // and the input shape go away so nothing stays clickable.
        self.underlay.borrow_mut().clear_interaction_presentation();
        self.overlay
            .borrow_mut()
            .present_overlay_surfaces(None, &[]);
    }

    fn retain_split_handle_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        // This is the only bulk destruction path for resident panels. Callers
        // pass the Known Space set; an empty set retires everything.
        self.underlay.borrow_mut().retain_handle_spaces(spaces);
        self.overlay.borrow_mut().retain_overlay_spaces(spaces);
    }

    fn set_cursor(&mut self, cursor: PointerCursor) {
        // The daemon cancels gestures by setting the arrow cursor. That is the
        // one signal that a frozen drag shape must be released even if the
        // matching mouse up never arrived (Space switch, pause, lost display).
        if cursor == PointerCursor::Arrow {
            self.underlay.borrow_mut().release_drag_freeze();
        }
        self.overlay.borrow_mut().set_cursor(cursor);
    }
}

/// The backdrop port: BelowNormal surfaces go to the band/handle panel,
/// Floating surfaces to the overlay. The daemon never learns about the split.
pub(crate) struct LevelDispatchBackdrop {
    band: SharedUnderlay,
    overlay: SharedSystemInteraction,
    presentation: BackdropPresentationSpec,
}

impl LevelDispatchBackdrop {
    pub(crate) fn new(
        band: SharedUnderlay,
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
        self.band.borrow_mut().present(space, &routing.band);
        self.overlay
            .borrow_mut()
            .present_overlay_surfaces(space, &routing.overlay);
    }

    fn retain_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        self.band.borrow_mut().retain_spaces(spaces);
    }
}
