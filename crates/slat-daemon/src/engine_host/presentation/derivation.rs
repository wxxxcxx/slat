//! Per-tick full-state presentation derivation.
//!
//! The daemon recomputes every presentation declaration from the state in
//! hand and the implementation package diffs the full state internally; there
//! is no daemon-side presentation cache and no event-driven bypass.

use super::*;
use slat_platform_api::PointerCursor;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Derive and deliver the complete presentation state for the current
    /// tick: retained Spaces, resident Toast windows, every visible Space's
    /// Split Handles, the current Space's backdrop and Slot Drag Handle, and
    /// the pointer cursor. Idempotent: the implementation package diffs the
    /// full state, so repeating the same derivation forwards nothing.
    pub(in crate::engine_host) fn sync_presentation_state(&mut self, now: Instant) {
        let known_spaces = self
            .spaces
            .known_spaces()
            .into_iter()
            .collect::<BTreeSet<_>>();
        self.presentation_port.retain_spaces(&known_spaces);
        let displays = self.desktop.displays().ok();
        if let Some(displays) = displays.as_deref() {
            self.sync_toast_windows(displays);
        }
        if self.facts.effective_tiling_enabled()
            && self.desktop_io_enabled
            && let Some(displays) = displays.as_deref()
        {
            for (space, display) in self.visible_spaces_from(displays) {
                if slat_platform_api::legacy::current_space_is_fullscreen(&display) {
                    continue;
                }
                self.present_split_handles_for_space(space, &display);
            }
        }
        self.derive_backdrop_presentation(now, displays.as_deref(), false, false);
        self.presentation_port
            .set_cursor(self.derived_pointer_cursor());
    }

    /// The cursor implied by the current gestures and pointer facts, without
    /// relying on a stored presentation value.
    pub(in crate::engine_host) fn derived_pointer_cursor(
        &self,
    ) -> slat_platform_api::PointerCursor {
        use slat_platform_api::PointerCursor;
        if self.standins.controls_pressed() {
            return PointerCursor::Arrow;
        }
        if self.slot_drag.is_some() {
            return PointerCursor::ClosedHand;
        }
        if self.split_handle_drag.is_active() {
            return self
                .split_handle_drag
                .cursor()
                .unwrap_or(PointerCursor::Arrow);
        }
        self.desktop
            .pointer_location()
            .ok()
            .map(|point| self.idle_pointer_cursor_at(point))
            .unwrap_or(PointerCursor::Arrow)
    }

    /// Derive the current Space's backdrop and Slot Drag Handle from the state
    /// in hand. `displays` is the tick's already-read display inventory;
    /// `None` means unreadable. `refresh_stack` is true at event entry points
    /// (a fresh presentation stamps the current WindowServer stack) and false
    /// for the per-tick derivation, which reuses the snapshot the tick's own
    /// overlay probe already refreshed.
    pub(in crate::engine_host) fn derive_backdrop_presentation(
        &mut self,
        now: Instant,
        displays: Option<&[DisplayInfo]>,
        refresh_stack: bool,
        report_unreadable: bool,
    ) {
        let current_space = self.spaces.current_space();
        if !self.facts.effective_tiling_enabled() {
            // A global clear is a hover-context reset too: nothing may stay
            // revealed across a pause or tiling-off (ADR-0043 §5).
            self.reset_overlay_reveal_context();
            self.presentation_port.clear_interaction();
            self.presentation_port.sync_backdrop(None, &[]);
            return;
        }
        if !self.desktop_io_enabled {
            self.hide_slot_drag_handle(current_space);
            self.presentation_port.sync_backdrop(None, &[]);
            return;
        }
        let Some(displays) = displays else {
            if report_unreadable {
                self.report_error(
                    "active display unreadable",
                    "display inventory unreadable".into(),
                );
            }
            self.hide_slot_drag_handle(current_space);
            self.presentation_port.sync_backdrop(None, &[]);
            return;
        };
        if let Some(space) = current_space {
            let visible: BTreeSet<slat_platform_api::legacy::SpaceId> = displays
                .iter()
                .filter_map(|display| display.current_space)
                .collect();
            if !visible.is_empty() && !visible.contains(&space) {
                // A per-Space window binds to whichever Space is frontmost when
                // it first orders in, and re-ordering never rebinds it
                // (ADR-0024). `SpaceChanged` reaches this path before the next
                // reconcile has adopted the new active Space, so presenting the
                // old Space's surfaces here would bind its windows to the
                // visible Space. Clear the stale Space instead and let the next
                // pass present the real one.
                self.hide_slot_drag_handle(current_space);
                self.presentation_port.sync_backdrop(current_space, &[]);
                return;
            }
        }
        let Some(display) = self.presentation_display_in(displays) else {
            if report_unreadable {
                self.report_error(
                    "active display unreadable",
                    "display inventory was empty".into(),
                );
            }
            self.hide_slot_drag_handle(current_space);
            self.presentation_port.sync_backdrop(None, &[]);
            return;
        };
        let Some(view) = self.spaces.current_view() else {
            self.hide_slot_drag_handle(current_space);
            self.presentation_port.sync_backdrop(None, &[]);
            return;
        };
        let tree = view.spine_tree();
        let focus_owner = view.focus_owner(self.focus_event());
        // Only a live focus event that names a tiled window of this Space
        // draws the resident focus border. Floating, unmanaged, fullscreen and
        // unfocused windows pass `None`; `view.focus_owner`'s entry fallback
        // must never be used here.
        let focused = self
            .focus_event()
            .filter(|window| view.window_chain().contains(*window));
        let hovered = self.slot_handle_hovered();
        // Maximize keeps the target focused but parks every neighbour, so the
        // Slot Drag Handle would still point at the target's old Slot inside a
        // layout the screen no longer shows. Retract it for the maximizing
        // Space; the next present after exit derives it from the restored tree.
        // A live Slot Drag owns the gesture: the source Slot's handle hides
        // for the length of the drag so it never freezes in place beside the
        // lifted cover (`.scratch/window-drag-redesign/` §2.1). The panel
        // keeps receiving the drag through its frozen mouse-down shape.
        let slot_drag_live = self.slot_drag.is_some();
        let slot_drag_handle = (!slot_drag_live)
            .then_some(current_space)
            .flatten()
            .filter(|space| !self.space_is_maximizing(*space))
            .and_then(|space| {
                SlotDragState::handle_placement_for(
                    space,
                    &tree,
                    hovered,
                    focus_owner,
                    display.visible_frame,
                    slat_platform_api::legacy::InteractionPresentationSpec::default(),
                )
            });
        self.present_slot_drag_handle_at(now, current_space, slot_drag_handle, refresh_stack);

        // A Split Handle press draws only the highlighted divider on the
        // Overlay: no `SplitResize` band, so pressing a root seam never
        // outlines every window on the Space (`.scratch/split-handle-polish/`
        // spec §2.2).
        let split_resize = None;
        let (drag_source, drag_targets, drag_target_active) = match self
            .slot_drag
            .as_ref()
            .filter(|slot_drag| self.slot_drag_is_current(slot_drag))
        {
            Some(slot_drag) => (
                Some(slot_drag.source_window()),
                slot_drag.target_windows().collect(),
                self.slot_drag_hover,
            ),
            None => (None, Vec::new(), None),
        };
        let maximized = self.spaces.maximize_target();
        let candidates = BackdropCandidates {
            maximized,
            drag_source,
            drag_targets,
            drag_target_active,
            split_resize,
            focused,
        };
        // The maximized border hugs the single-window tiling rect: its layer
        // is the target rect expanded by the border width, inside the padding
        // ring between the window and `visible_frame`.
        let maximized_border_rect = slat_platform_api::legacy::maximized_border_rect(
            display.visible_frame,
            tree.config.space_padding,
            tree.config.container_padding,
            slat_platform_api::legacy::BACKDROP_MAXIMIZED_BORDER_WIDTH,
        );
        let surfaces = backdrop_surfaces(
            &tree,
            display.visible_frame,
            maximized_border_rect,
            &self.backdrop_presentation,
            &candidates,
        );
        // Every remaining band state (the three drag states, the resize
        // region and the maximized ring) must reach its presenter: the ring
        // draws in the space a covering window leaves uncovered, and a resize
        // region has no window of its own to be covered by.
        self.presentation_port
            .sync_backdrop(current_space, &surfaces);
    }

    /// The display the current Space is presented on, from an inventory the
    /// caller already read. Never reports a diagnostic.
    fn presentation_display_in(&self, displays: &[DisplayInfo]) -> Option<DisplayInfo> {
        let current_space = self.spaces.current_space();
        current_space
            .and_then(|space| slat_platform_api::legacy::owner_display(displays, space))
            .or_else(|| displays.iter().find(|display| display.is_active))
            .or_else(|| displays.first())
            .cloned()
    }

    /// The cursor for a pointer that no gesture owns: the Split Divider the
    /// pointer reveals, else the revealed Slot Drag Handle, else the arrow.
    pub(in crate::engine_host) fn idle_pointer_cursor_at(
        &self,
        point: slat_platform_api::legacy::Point,
    ) -> PointerCursor {
        // `.scratch/split-divider/spec.md`: only hot-zone pixels no window
        // covers take the resize cursor. A pointer over a covered pixel is
        // over the window above the divider, so it keeps the arrow and its
        // click falls through.
        let resize = self
            .current_split_handle_placements()
            .iter()
            .find(|placement| self.overlay_reveal.divider_reveals_at(placement, point))
            .map(PointerCursor::for_handle);
        resize
            .or_else(|| {
                // ADR-0043 §5 (ticket 02): the handle's cursor follows the
                // reveal verdict, not the raw placement rectangle. A hidden
                // handle gives no directional cursor, so leaving the visible
                // region restores the arrow instead of sticking to the open
                // hand.
                self.current_slot_drag_handle_placement()
                    .filter(|_| self.overlay_reveal.slot_accepts_drag_at(point))
                    .map(|_| PointerCursor::OpenHand)
            })
            .unwrap_or(PointerCursor::Arrow)
    }
}
