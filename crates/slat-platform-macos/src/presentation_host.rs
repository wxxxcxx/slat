//! Full-state presentation sync over the implementation package's existing
//! Underlay / Floating Overlay ports.
//!
//! `Presentation` is declarative: the daemon hands the full current state
//! every tick and this host diffs it internally, forwarding only changes. The
//! caches live here, never in the daemon. Toast presentation is the one
//! edge-triggered intent and is forwarded once per call.

use crate::tick::{MacosTickHub, TickTarget};
use slat_core::{DisplayId, SpaceId};
use slat_platform_api::legacy::{BackdropPresenting, InteractionPresenting};
use slat_platform_api::{
    BackdropSurface, PointerCursor, Presentation, SlotDragHandlePlacement, SplitHandlePlacement,
    ToastDisplayAnchor, ToastFrame, ToastSpec,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::Instant;

mod toast_seam;

use toast_seam::{domain_spec, domain_text};

/// Presentation-owned time state (toast lifetimes, underlay transitions,
/// overlay affinity retries) advanced from the single tick's
/// `Platform::advance(now)` through the shared hub.
struct PresentationTick {
    backdrop: Rc<RefCell<Box<dyn BackdropPresenting>>>,
    interaction: Rc<RefCell<Box<dyn InteractionPresenting>>>,
}

impl TickTarget for PresentationTick {
    fn advance(&mut self, now: Instant) {
        self.backdrop.borrow_mut().advance(now);
        self.interaction.borrow_mut().advance(now);
    }

    fn next_deadline(&self, frame: std::time::Duration) -> Option<Instant> {
        let backdrop = self.backdrop.borrow().next_deadline(frame);
        let interaction = self.interaction.borrow().next_deadline(frame);
        match (backdrop, interaction) {
            (Some(left), Some(right)) => Some(left.min(right)),
            (left, right) => left.or(right),
        }
    }
}

pub struct MacosPresentation {
    backdrop: Rc<RefCell<Box<dyn BackdropPresenting>>>,
    interaction: Rc<RefCell<Box<dyn InteractionPresenting>>>,
    backdrops: BTreeMap<Option<SpaceId>, Vec<BackdropSurface>>,
    slot_handles: BTreeMap<SpaceId, Option<SlotDragHandlePlacement>>,
    split_handles: BTreeMap<SpaceId, Vec<SplitHandlePlacement>>,
    toast_displays: Vec<ToastDisplayAnchor>,
    cursor: Option<PointerCursor>,
    retained_spaces: Option<BTreeSet<SpaceId>>,
    standin_controls_enabled: bool,
    standin_controls_configured: bool,
}

impl MacosPresentation {
    pub fn new(
        backdrop: Box<dyn BackdropPresenting>,
        interaction: Box<dyn InteractionPresenting>,
    ) -> Self {
        Self::with_shared(
            Rc::new(RefCell::new(backdrop)),
            Rc::new(RefCell::new(interaction)),
        )
    }

    /// Composition-root constructor: register the presentation's time state
    /// with the implementation tick hub so `Platform::advance(now)` reaches it.
    pub fn new_with_tick(
        hub: MacosTickHub,
        backdrop: Box<dyn BackdropPresenting>,
        interaction: Box<dyn InteractionPresenting>,
    ) -> Self {
        let backdrop = Rc::new(RefCell::new(backdrop));
        let interaction = Rc::new(RefCell::new(interaction));
        hub.register(Rc::new(RefCell::new(PresentationTick {
            backdrop: Rc::clone(&backdrop),
            interaction: Rc::clone(&interaction),
        })));
        Self::with_shared(backdrop, interaction)
    }

    fn with_shared(
        backdrop: Rc<RefCell<Box<dyn BackdropPresenting>>>,
        interaction: Rc<RefCell<Box<dyn InteractionPresenting>>>,
    ) -> Self {
        Self {
            backdrop,
            interaction,
            backdrops: BTreeMap::new(),
            slot_handles: BTreeMap::new(),
            split_handles: BTreeMap::new(),
            toast_displays: Vec::new(),
            cursor: None,
            retained_spaces: None,
            standin_controls_enabled: true,
            standin_controls_configured: false,
        }
    }

    pub const fn standin_controls_enabled(&self) -> bool {
        self.standin_controls_enabled
    }
}

impl Presentation for MacosPresentation {
    fn sync_backdrop(&mut self, space: Option<SpaceId>, surfaces: &[BackdropSurface]) {
        if self
            .backdrops
            .get(&space)
            .is_some_and(|cached| cached == surfaces)
        {
            return;
        }
        self.backdrops.insert(space, surfaces.to_vec());
        self.backdrop.borrow_mut().present(space, surfaces);
    }

    fn sync_slot_drag_handle(
        &mut self,
        space: SpaceId,
        placement: Option<SlotDragHandlePlacement>,
    ) {
        if self.slot_handles.get(&space) == Some(&placement) {
            return;
        }
        self.slot_handles.insert(space, placement.clone());
        self.interaction
            .borrow_mut()
            .update_slot_drag_handle_for_space(space, placement);
    }

    fn sync_split_handles(&mut self, space: SpaceId, placements: &[SplitHandlePlacement]) {
        if self
            .split_handles
            .get(&space)
            .is_some_and(|cached| cached == placements)
        {
            return;
        }
        self.split_handles.insert(space, placements.to_vec());
        self.interaction
            .borrow_mut()
            .update_split_handles_for_space(space, placements);
    }

    fn sync_toast_displays(&mut self, displays: &[ToastDisplayAnchor]) {
        if self.toast_displays == displays {
            return;
        }
        self.toast_displays = displays.to_vec();
        let anchors: Vec<(DisplayId, slat_core::Rect)> = displays
            .iter()
            .map(|anchor| (anchor.display.clone(), anchor.display_frame))
            .collect();
        self.interaction.borrow_mut().sync_toast_displays(&anchors);
    }

    fn clear_interaction(&mut self) {
        self.backdrops.clear();
        self.slot_handles.clear();
        self.split_handles.clear();
        self.interaction
            .borrow_mut()
            .clear_interaction_presentation();
    }

    fn retain_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        if self.retained_spaces.as_ref() == Some(spaces) {
            return;
        }
        self.retained_spaces = Some(spaces.clone());
        self.backdrops.retain(|key, _| match key {
            Some(space) => spaces.contains(space),
            None => false,
        });
        self.slot_handles.retain(|space, _| spaces.contains(space));
        self.split_handles.retain(|space, _| spaces.contains(space));
        self.interaction
            .borrow_mut()
            .retain_split_handle_spaces(spaces);
        self.backdrop.borrow_mut().retain_spaces(spaces);
    }

    fn set_cursor(&mut self, cursor: PointerCursor) {
        if self.cursor == Some(cursor) {
            return;
        }
        self.cursor = Some(cursor);
        self.interaction.borrow_mut().set_cursor(cursor);
    }

    fn present_toast(
        &mut self,
        display: &DisplayId,
        frame: ToastFrame,
        text: &slat_platform_api::ToastText,
        spec: &ToastSpec,
    ) {
        // Edge-triggered: no dedupe cache; one call, one presentation.
        let domain_text = domain_text(text);
        let domain_spec = domain_spec(spec);
        self.interaction.borrow_mut().present_toast(
            display,
            frame.display_frame,
            frame.visible_frame,
            &domain_text,
            &domain_spec,
        );
    }

    fn set_standin_controls_enabled(&mut self, enabled: bool) {
        if self.standin_controls_configured && self.standin_controls_enabled == enabled {
            return;
        }
        self.standin_controls_configured = true;
        self.standin_controls_enabled = enabled;
    }
}

#[cfg(test)]
mod tests;
