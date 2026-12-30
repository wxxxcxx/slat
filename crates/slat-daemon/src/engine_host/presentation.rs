use super::*;

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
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
                if slat_domain::current_space_is_fullscreen(&display) {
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
        if self.controls.pressed().is_some() {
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
            let visible: BTreeSet<slat_domain::SpaceId> = displays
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
                    slat_domain::InteractionPresentationSpec::default(),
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
        let maximized_border_rect = slat_domain::maximized_border_rect(
            display.visible_frame,
            tree.config.space_padding,
            tree.config.container_padding,
            slat_domain::BACKDROP_MAXIMIZED_BORDER_WIDTH,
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
            .and_then(|space| slat_domain::owner_display(displays, space))
            .or_else(|| displays.iter().find(|display| display.is_active))
            .or_else(|| displays.first())
            .cloned()
    }

    /// Present one Space's Split Handles from its current spine tree. While the
    /// Space maximizes the placement list is empty, which retracts the layers
    /// without destroying the resident Underlay panel (ADR-0028).
    ///
    /// Each placement carries the divider state the hover presenter holds for
    /// it (`.scratch/split-divider/spec.md`): the daemon is the only place that
    /// knows the pointer verdict, so the platform paints what it is handed.
    pub(super) fn present_split_handles_for_space(
        &mut self,
        space: slat_domain::SpaceId,
        display: &DisplayInfo,
    ) {
        let mut placements = if self.space_is_maximizing(space) {
            Vec::new()
        } else {
            self.spaces
                .view(space)
                .map(|view| {
                    let tree = view.spine_tree();
                    split_handle_placements(&tree, display.visible_frame)
                })
                .unwrap_or_default()
        };
        self.stamp_divider_states(space, &mut placements);
        self.presentation_port
            .sync_split_handles(space, &placements);
    }

    /// Delivers `placements` for `space` with each divider's painted state
    /// stamped from the hover presenter. Every delivery path funnels through
    /// here so a line never presents with a stale state.
    pub(in crate::engine_host) fn present_split_handles_with_divider_state(
        &mut self,
        space: slat_domain::SpaceId,
        placements: &[slat_domain::SplitHandlePlacement],
    ) {
        let mut stamped = placements.to_vec();
        self.stamp_divider_states(space, &mut stamped);
        self.presentation_port.sync_split_handles(space, &stamped);
    }

    /// Stamps the presenter's verdict onto placements of the current Space.
    /// Another Space's dividers are carried on that Space's Overlay while the
    /// pointer is elsewhere: they present `Idle`, keep no hover and carry no
    /// visible pixel, so they never install an input shape.
    fn stamp_divider_states(
        &self,
        space: slat_domain::SpaceId,
        placements: &mut [slat_domain::SplitHandlePlacement],
    ) {
        let current = self.spaces.current_space() == Some(space);
        for placement in placements.iter_mut() {
            placement.state = if current {
                self.overlay_reveal.divider_state(placement)
            } else {
                slat_domain::SplitDividerState::Idle
            };
            placement.visible_rects = if current {
                self.overlay_reveal.divider_visible_rects(placement)
            } else {
                Vec::new()
            };
        }
    }

    pub(super) fn present_visible_space_handles(
        &mut self,
        visible: &[(slat_domain::SpaceId, DisplayInfo)],
    ) {
        for (space, display) in visible {
            // A native fullscreen Space takes no split handles: Slat does not
            // tile it (spec §6.1/§6.2), so a handle there would be an
            // interactive surface for a layout that does not exist. This is a
            // presentation-only skip; the gesture cleanup and stand-in paths
            // keep their existing Visible Space semantics.
            if slat_domain::current_space_is_fullscreen(display) {
                continue;
            }
            self.present_split_handles_for_space(*space, display);
        }
        // Retire handles only for Spaces that no longer exist in the engine.
        // Visible Spaces keep their resident windows when they leave the
        // screen: macOS hides them, and switching back shows them without a
        // rebuild.
        let known_spaces = self
            .spaces
            .known_spaces()
            .into_iter()
            .collect::<BTreeSet<_>>();
        self.presentation_port.retain_spaces(&known_spaces);
    }

    pub(super) fn cancel_pointer_interactions_outside_visible_spaces(&mut self) {
        match self.visible_spaces() {
            Ok(visible) => {
                let visible_spaces = visible
                    .iter()
                    .map(|(space, _)| *space)
                    .collect::<BTreeSet<_>>();
                self.cancel_pointer_interactions_not_visible(&visible_spaces);
            }
            Err(error) => {
                self.report_error("visible display Spaces unreadable", error);
                // If current visibility is unreadable, preserving a live drag
                // risks applying its next event to a different current Space.
                self.cancel_all_pointer_interactions();
            }
        }
    }

    /// Tear down every transient presentation layer after tiling turned off:
    /// the user's Toggle, or Stage Manager enabling (which disables tiling,
    /// ADR-0043 §5).
    ///
    /// Tiling-off is a global mode change, not a Space switch: clear every
    /// layer and shape but keep the overlays resident (D3). Resuming tiling
    /// repopulates them from the next layout pass. Pointer interactions are
    /// cancelled first so no in-flight gesture applies an event to a layer
    /// that is being torn down; the backdrop is emptied last so it never
    /// shows through a layer that is still up.
    pub(super) fn clear_tiling_presentation(&mut self) {
        // Clear Tiling Presentation owns every transient layout mode, Monocle
        // included: the active maximize exits (the toggle already restored the
        // parked windows, this lands the target back in its slot) and no Space
        // keeps the flag for a tiling that is off.
        self.close_maximize_modes();
        self.cancel_all_pointer_interactions();
        self.reset_standin_controls();
        self.reset_overlay_reveal_context();
        self.presentation_port.clear_interaction();
        let release_windows = self.presentation.release_proxy_windows();
        if release_windows.is_empty() {
            self.standins.teardown(StandInTeardown::DismissAll);
        } else {
            self.standins
                .teardown(StandInTeardown::DismissExcept(release_windows));
        }
        self.presentation_port.sync_backdrop(None, &[]);
    }

    /// Present the focus a command just adopted: activate the window in the
    /// visible Space, raise floating windows when the owner is floating, and
    /// re-present the backdrop for the new focus.
    pub(super) fn present_adopted_focus(
        &mut self,
        focused_window: Option<WindowId>,
        owner: FocusOwner,
    ) {
        if let Some(window_id) = focused_window {
            self.activate_in_visible_space(window_id, ActivationSpaceOrigin::Command);
        }
        if owner.is_floating() {
            self.raise_floating_windows();
        }
        self.present_backdrop();
    }

    pub(super) fn refresh_visible_split_handles(&mut self) {
        if !self.facts.effective_tiling_enabled() {
            // Tiling-off and global pauses have no interactive handles, even
            // when an explicit Space command triggers this refresh. The
            // windows stay resident.
            self.reset_overlay_reveal_context();
            self.presentation_port.clear_interaction();
            return;
        }
        let visible = match self.visible_spaces() {
            Ok(visible) => visible,
            Err(error) => {
                self.report_error("visible display Spaces unreadable", error);
                return;
            }
        };
        let visible_spaces = visible
            .iter()
            .map(|(space, _)| *space)
            .collect::<BTreeSet<_>>();
        self.cancel_pointer_interactions_not_visible(&visible_spaces);
        self.present_visible_space_handles(&visible);
    }

    pub(super) fn present_current_interaction(&mut self) {
        let space = self.spaces.current_space();
        let display = space.and_then(|space| {
            self.desktop
                .displays()
                .ok()
                .and_then(|displays| slat_domain::owner_display(&displays, space).cloned())
        });
        if let (Some(space), Some(display)) = (space, display) {
            self.present_split_handles_for_space(space, &display);
        }
        self.present_backdrop();
    }

    /// The engine-loop boundary for both Overlay members: consume the single
    /// recompute trigger, re-judge the pointer that actually is where it is,
    /// advance both exit deadlines, and deliver the flips.
    ///
    /// The recompute triggers (window-stack facts, the session-window poll, a
    /// completed layout pass) only mark the shared snapshot dirty; this is
    /// where that mark is consumed, and every member judges against the same
    /// single stack read. Geometry is enumerated only when a judged point
    /// exists to re-judge, so an idle engine iteration adds no display read.
    ///
    /// The pointer is re-read here rather than trusted from the last event: a
    /// `MouseMoved` that never reached the daemon must not pin a reveal on
    /// screen forever (ADR-0043 §5, `.scratch/split-divider/spec.md`).
    pub(super) fn advance_overlay_reveal(&mut self, now: Instant) {
        if !self.facts.effective_tiling_enabled() {
            return;
        }
        // A flying stand-in owns the screen: its AppKit-driven cover is the
        // visible truth, so hover probing would only pay synchronous
        // WindowServer IPC for a layout nobody sees until the flight lands.
        if self.has_active_stand_in_flights() {
            // The flight moved covers over the layout: the first tick after it
            // lands must probe again even if the pointer never moved.
            self.mark_overlay_reveal_probe_dirty();
            return;
        }
        let gesture_active = self.slot_drag.is_some() || self.split_handle_drag.is_active();
        let pointer = self.desktop.pointer_location().ok();
        // Same pointer, clean layout, no countdown: nothing this tick could
        // change, so skip both the hit-test enumerate and the display reads.
        if !gesture_active
            && let Some(point) = pointer
            && self.last_overlay_reveal_pointer == Some(point)
            && !self.overlay_reveal_probe_dirty
            && !self.overlay_reveal.has_active_timer(now)
        {
            return;
        }
        let Some(space) = self.spaces.current_space() else {
            self.record_overlay_reveal_probe(pointer);
            return;
        };
        let judged = self.overlay_reveal.needs_divider_placements();
        let hover_probe = !gesture_active && pointer.is_some();
        // One display read serves both the hover target and the divider
        // placements of this tick; never ask the WindowServer twice.
        let display = if judged || (hover_probe && self.slot_hover_has_display_context()) {
            self.target_display()
        } else {
            None
        };
        // A window can slide under a resting pointer, or leave from under it,
        // without a pointer event: re-resolve the hovered Slot here so the
        // handle follows the window the pointer really is over (ticket 142).
        if hover_probe && let Some(point) = pointer {
            self.refresh_slot_handle_hovered_on(point, display.as_ref());
        }
        let mut dividers = if judged {
            display
                .as_ref()
                .map(|display| self.split_handle_placements_for(display))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let gesture = self.overlay_gesture(&dividers);
        let ctx = RevealContext {
            space,
            gesture,
            // The judged point is re-read by the module: a placement here
            // would force a layout compute on every idle iteration.
            slot: None,
            dividers: if judged {
                Some(dividers.as_mut_slice())
            } else {
                None
            },
        };
        let update = self.overlay_reveal.advance(ctx, &self.desktop, now);
        self.report_overlay_unreadable(update.unreadable_episode_started);
        if update.slot != RevealChange::Unchanged {
            self.deliver_slot_verdict(space, now, display.as_ref());
        }
        if judged && update.divider != RevealChange::Unchanged {
            self.present_split_handles_with_divider_state(space, &dividers);
        }
        self.record_overlay_reveal_probe(pointer);
    }

    fn record_overlay_reveal_probe(&mut self, pointer: Option<slat_domain::Point>) {
        if let Some(point) = pointer {
            self.last_overlay_reveal_pointer = Some(point);
            self.overlay_reveal_probe_dirty = false;
        }
    }

    /// Force the next tick to probe the overlay reveal inputs even if the
    /// pointer has not moved.
    pub(in crate::engine_host) fn mark_overlay_reveal_probe_dirty(&mut self) {
        self.overlay_reveal_probe_dirty = true;
    }

    /// Mark the overlay reveal snapshot stale and force the next tick to
    /// re-probe even if the pointer has not moved.
    pub(in crate::engine_host) fn mark_overlay_stack_dirty(&mut self) {
        self.mark_overlay_reveal_probe_dirty();
        self.overlay_reveal.mark_stack_dirty();
    }

    /// Reset the overlay reveal context and force the next tick to re-probe.
    pub(in crate::engine_host) fn reset_overlay_reveal_context(&mut self) {
        self.mark_overlay_reveal_probe_dirty();
        self.overlay_reveal.reset_context();
    }

    /// One pointer fact through the single Overlay Reveal seam: the tiled Slot
    /// under the pointer is re-resolved first, then both members are judged
    /// against one shared stack read and their flips delivered.
    pub(super) fn overlay_pointer_moved(&mut self, point: slat_domain::Point, now: Instant) {
        self.judge_overlay(point, now, true, true);
    }

    /// The press/release path: both members are judged, but the Slot target is
    /// left where it is and its verdict is not re-delivered. A press does not
    /// present a bar by itself, and the gesture owns the Slot it started from;
    /// a Split Handle press still repaints the pressed divider `Dragging`.
    pub(super) fn overlay_pointer_judged(&mut self, point: slat_domain::Point, now: Instant) {
        self.judge_overlay(point, now, false, false);
    }

    fn judge_overlay(
        &mut self,
        point: slat_domain::Point,
        now: Instant,
        resolve_target: bool,
        deliver_slot: bool,
    ) {
        if !self.facts.effective_tiling_enabled() {
            return;
        }
        let Some(space) = self.spaces.current_space() else {
            return;
        };
        // The bar belongs to the window under the pointer. A live gesture owns
        // the pointer instead: the target it started from must not move.
        if resolve_target && self.slot_drag.is_none() && !self.split_handle_drag.is_active() {
            self.refresh_slot_handle_hovered(point);
        }
        let mut slot = self.current_slot_drag_handle_placement();
        let mut dividers = self.current_split_handle_placements();
        let gesture = self.overlay_gesture(&dividers);
        let ctx = RevealContext {
            space,
            gesture,
            slot: slot.as_mut(),
            dividers: Some(dividers.as_mut_slice()),
        };
        let update = self
            .overlay_reveal
            .pointer_moved(ctx, point, &self.desktop, now);
        self.report_overlay_unreadable(update.unreadable_episode_started);
        if deliver_slot && update.slot != RevealChange::Unchanged {
            self.presentation_port.sync_slot_drag_handle(space, slot);
        }
        if update.divider != RevealChange::Unchanged {
            self.present_split_handles_with_divider_state(space, &dividers);
        }
    }

    /// The gesture the pointer is committed to, from the engine's own drag
    /// states: the module never stores a second copy of a gesture.
    fn overlay_gesture(&self, dividers: &[slat_domain::SplitHandlePlacement]) -> Gesture {
        if self.slot_drag.is_some() {
            return Gesture::SlotDrag;
        }
        if self.split_handle_drag.is_active() {
            return self
                .split_handle_drag
                .current_placement(dividers)
                .map_or(Gesture::None, Gesture::split_handle_drag);
        }
        Gesture::None
    }

    /// Deliver a Slot verdict the tick produced: the placement is recomputed
    /// and stamped here, and a flip to hidden with no placement is an explicit
    /// hide, never a silent drop (`.scratch/overlay-reveal/spec.md` Q8).
    fn deliver_slot_verdict(
        &mut self,
        space: slat_domain::SpaceId,
        now: Instant,
        display: Option<&slat_domain::DisplayInfo>,
    ) {
        let Some(mut placement) =
            display.and_then(|display| self.current_slot_drag_handle_placement_on(display))
        else {
            self.presentation_port.sync_slot_drag_handle(space, None);
            return;
        };
        let point = self.desktop.pointer_location().ok();
        let update = self
            .overlay_reveal
            .present_slot(&mut placement, point, &self.desktop, now);
        self.report_overlay_unreadable(update.unreadable_episode_started);
        self.presentation_port
            .sync_slot_drag_handle(space, Some(placement));
    }

    /// One diagnostic per unreadable-stack episode: every Overlay member hides
    /// at once and the user must be able to see why nothing reveals.
    pub(in crate::engine_host) fn report_overlay_unreadable(&self, started: bool) {
        if !started {
            return;
        }
        self.report_error(
            overlay_reveal::UNREADABLE_MESSAGE,
            "the WindowServer hit-test order could not be read; every overlay \
             member hides until the next successful read"
                .into(),
        );
    }

    /// Hides the current Space's Slot Drag Handle without destroying it. Other
    /// Spaces keep their own resident handles.
    pub(super) fn hide_slot_drag_handle(&mut self, space: Option<slat_domain::SpaceId>) {
        // A hidden handle has no hover context: the reveal machine resets and
        // the next present recomputes the visible difference from scratch
        // (ADR-0043 §5 — hover is a pointer fact about one placement, never
        // carried across contexts such as a Space switch or a pause).
        self.overlay_reveal.reset_slot();
        if let Some(space) = space {
            self.presentation_port.sync_slot_drag_handle(space, None);
        }
    }

    /// Deliver one Slot Drag Handle with the caller's injected `now`. A cached
    /// stack read reuses the snapshot the tick already refreshed, so the
    /// per-tick derivation adds no WindowServer hit-test read.
    pub(super) fn present_slot_drag_handle_at(
        &mut self,
        now: Instant,
        current_space: Option<slat_domain::SpaceId>,
        placement: Option<slat_domain::SlotDragHandlePlacement>,
        refresh_stack: bool,
    ) {
        match placement {
            Some(mut placement) => {
                let point = self.desktop.pointer_location().ok();
                let update = if refresh_stack {
                    self.overlay_reveal
                        .present_slot(&mut placement, point, &self.desktop, now)
                } else {
                    self.overlay_reveal.present_slot_from_current_stack(
                        &mut placement,
                        point,
                        &self.desktop,
                        now,
                    )
                };
                self.report_overlay_unreadable(update.unreadable_episode_started);
                let space = placement.space_id;
                self.presentation_port
                    .sync_slot_drag_handle(space, Some(placement));
            }
            None => self.hide_slot_drag_handle(current_space),
        }
    }
}
