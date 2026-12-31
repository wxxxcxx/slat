//! Composition-root routing between the Underlay panel and the Floating
//! Overlay.
//!
//! `EngineHost` still calls one `InteractionPresenting` and one
//! `BackdropPresenting`. The ports split by carrier (ADR-0038, revised by
//! ADR-0043 ticket 02): the Underlay keeps the resident bands, the maximized
//! border and every Split Handle; the Floating Overlay keeps the transient
//! feedback (drag outlines, the split resize highlight) plus the resident Slot
//! Drag Handle, whose hover-gated input shape it installs only while the
//! daemon's reveal verdict says so. This module owns the only handle to the
//! shared presenters and forwards the port calls.

use crate::presentation_specs::BackdropPresentationSpec;
use crate::{SystemInteraction, SystemUnderlay};
use slat_platform_api::legacy::{
    BackdropPresenting, BackdropRouting, BackdropSurface, InteractionPresenting, PointerCursor,
    SlotDragHandlePlacement, SpaceId, SplitHandlePlacement,
};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

pub(crate) type SharedUnderlay = Rc<RefCell<SystemUnderlay>>;
pub(crate) type SharedSystemInteraction = Rc<RefCell<SystemInteraction>>;

/// The interaction port half: backdrop bands live in the Underlay, every
/// interactive member (both handle kinds, the cursor, transient overlays) in
/// the Floating presenter (ADR-0045).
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
        // The Slot Drag Handle rides the Floating Overlay (ADR-0043, ticket
        // 02). The Space-less entry routes through the per-Space method; a
        // `None` has no Space to name, so it clears the slot presentation on
        // every resident overlay.
        match placement {
            Some(placement) => {
                self.update_slot_drag_handle_for_space(placement.space_id, Some(placement));
            }
            None => self.overlay.borrow_mut().clear_slot_handle_presentation(),
        }
    }

    fn update_slot_drag_handle_for_space(
        &mut self,
        space: SpaceId,
        placement: Option<SlotDragHandlePlacement>,
    ) {
        self.overlay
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
        // ADR-0045: the Split Divider rides the Floating Overlay, alongside the
        // Slot Drag Handle. Both handle kinds share the Overlay's one input
        // shape, so the Underlay is left with bands only.
        self.overlay
            .borrow_mut()
            .update_split_handles_for_space(space, placements);
    }

    fn clear_interaction_presentation(&mut self) {
        // Global pause keeps every panel and overlay resident; only the layers
        // and the input shapes go away so nothing stays clickable. The Overlay
        // carries every interactive member (ADR-0045), so clearing there is
        // enough; the Underlay's bands are pure drawing.
        let mut overlay = self.overlay.borrow_mut();
        overlay.clear_slot_handle_presentation();
        overlay.clear_toasts();
        overlay.present_overlay_surfaces(None, &[]);
    }

    fn retain_split_handle_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        // This is the only bulk destruction path for resident panels. Callers
        // pass the Known Space set; an empty set retires everything.
        self.underlay.borrow_mut().retain_handle_spaces(spaces);
        self.overlay.borrow_mut().retain_overlay_spaces(spaces);
    }

    fn present_toast(
        &mut self,
        display: &slat_platform_api::legacy::DisplayId,
        display_frame: slat_platform_api::legacy::Rect,
        visible_frame: slat_platform_api::legacy::Rect,
        text: &slat_platform_api::ToastText,
        spec: &slat_platform_api::ToastSpec,
    ) {
        // A Toast lives on its own resident cross-Space window, one per
        // display: it is not a member of any Space's Overlay and never joins
        // an input shape (`.scratch/toast-window/spec.md`).
        self.overlay
            .borrow_mut()
            .present_toast(display, display_frame, visible_frame, text, spec);
    }

    fn sync_toast_displays(
        &mut self,
        displays: &[(
            slat_platform_api::legacy::DisplayId,
            slat_platform_api::legacy::Rect,
        )],
    ) {
        self.overlay.borrow_mut().sync_toast_displays(displays);
    }

    fn set_cursor(&mut self, cursor: PointerCursor) {
        // The daemon cancels gestures by setting the arrow cursor. That is the
        // one signal that a frozen drag shape must be released even if the
        // matching mouse up never arrived (Space switch, pause, lost display).
        // The Overlay holds every interactive member (ADR-0045), so it is the
        // only carrier with a freeze to release.
        if cursor == PointerCursor::Arrow {
            self.overlay.borrow_mut().release_slot_drag_freeze();
        }
        self.overlay.borrow_mut().set_cursor(cursor);
    }

    fn advance(&mut self, now: std::time::Instant) {
        self.overlay.borrow_mut().advance(now);
    }

    fn next_deadline(&self, frame: std::time::Duration) -> Option<std::time::Instant> {
        self.overlay.borrow().next_deadline(frame)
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
        let mut routing = BackdropRouting::default();
        for surface in surfaces {
            if self.presentation.band_style(surface.state).is_some() {
                routing.band.push(*surface);
            }
            if self.presentation.overlay_paint(surface.state).is_some() {
                routing.overlay.push(*surface);
            }
        }
        self.band.borrow_mut().present(space, &routing.band);
        self.overlay
            .borrow_mut()
            .present_overlay_surfaces(space, &routing.overlay);
    }

    fn retain_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        self.band.borrow_mut().retain_spaces(spaces);
    }

    fn advance(&mut self, now: std::time::Instant) {
        self.band.borrow_mut().advance(now);
    }

    fn next_deadline(&self, frame: std::time::Duration) -> Option<std::time::Instant> {
        self.band.borrow().next_deadline(frame)
    }
}
