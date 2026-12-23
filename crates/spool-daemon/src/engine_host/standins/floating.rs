use super::*;

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(in crate::engine_host) fn present_backdrop(&mut self) {
        let current_space = self.spaces.current_space();
        if !self.facts.effective_tiling_enabled() {
            // A global clear is a hover-context reset too: nothing may stay
            // revealed across a pause or tiling-off (ADR-0043 §5).
            self.reset_overlay_reveal_context();
            self.interaction.clear_interaction_presentation();
            self.backdrop.present(None, &[]);
            return;
        }
        if !self.desktop_io_enabled {
            self.hide_slot_drag_handle(current_space);
            self.backdrop.present(None, &[]);
            return;
        }
        if let Some(space) = current_space
            && self.space_is_visible(space) == Some(false)
        {
            // A per-Space window binds to whichever Space is frontmost when it
            // first orders in, and re-ordering never rebinds it (ADR-0024).
            // `SpaceChanged` reaches this path before the next reconcile has
            // adopted the new active Space, so presenting the old Space's
            // surfaces here would bind its windows to the visible Space. Clear
            // the stale Space instead and let the next pass present the real
            // one.
            self.hide_slot_drag_handle(current_space);
            self.backdrop.present(current_space, &[]);
            return;
        }
        let Some(display) = self.target_display() else {
            self.hide_slot_drag_handle(current_space);
            self.backdrop.present(None, &[]);
            return;
        };
        let Some(view) = self.spaces.current_view() else {
            self.hide_slot_drag_handle(current_space);
            self.backdrop.present(None, &[]);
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
                    spool_domain::InteractionPresentationSpec::default(),
                )
            });
        self.present_slot_drag_handle(current_space, slot_drag_handle);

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
        let maximized_border_rect = spool_domain::maximized_border_rect(
            display.visible_frame,
            tree.config.space_padding,
            tree.config.container_padding,
            spool_domain::BACKDROP_MAXIMIZED_BORDER_WIDTH,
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
        self.backdrop.present(current_space, &surfaces);
    }

    pub(crate) fn poll_session_window_set(&mut self) {
        if !self.desktop_io_enabled {
            return;
        }
        let Ok(windows) = self
            .desktop
            .windows(WindowFilterOptions::anywhere_any_window(), None)
        else {
            return;
        };
        let snapshot = windows
            .into_iter()
            .filter(|window| window.layer == WindowLayer::Normal)
            .map(|window| (window.id, window.is_on_screen))
            .collect::<BTreeSet<_>>();
        if self.session_poll.observe(snapshot) {
            if self.slot_drag.is_some() {
                self.cancel_slot_drag();
            }
            // An unobserved application's window set changed: the handle's
            // visible difference is derived from the WindowServer stack, so
            // the change re-computes it at the next tick (ADR-0043 §2). The
            // Split Divider's occluder list reads the same stack.
            self.mark_overlay_stack_dirty();
            self.scheduler
                .mark_dirty(spool_domain::DirtyReason::SessionWindowSetChanged);
        }
    }

    pub(in crate::engine_host) fn poll_session_window_set_if_due(&mut self) {
        let now = Instant::now();
        // ADR-0011 fixes this fallback at one second. It is not the discovery
        // path for applications the daemon observes: their `AXWindowCreated`
        // attaches in the launch/activation batch. It only bounds how long an
        // unobserved or failed-to-observe application can go unnoticed.
        if self.session_poll.is_due(now) {
            self.session_poll.note_polled(now);
            self.poll_session_window_set();
        }
    }

    pub(in crate::engine_host) fn retain_managed_standins(&mut self) {
        let mut keep = self
            .spaces
            .tiling_window_ids()
            .into_iter()
            .collect::<BTreeSet<_>>();
        // Preserve stand-ins for any still-managed window currently in flight
        // (including floating siblings pushing out/pulling back during
        // Maximize) and parked proxies releasing to floating.
        let managed: BTreeSet<_> = self.spaces.managed_window_ids().into_iter().collect();
        keep.extend(
            self.presentation
                .animated_windows()
                .into_iter()
                .filter(|window_id| managed.contains(window_id)),
        );
        keep.extend(self.presentation.release_proxy_windows());
        self.standins.retain_presented(&keep);
        // A window the reconcile no longer manages (application terminated or
        // hidden without a per-window fact) must not keep a timeline alive to
        // re-present a dismissed cover (ticket 06).
        self.cancel_transitions_not_kept(&keep);
        // A window the reconcile no longer manages is not written again by
        // spool, frame timeline included.
        self.retain_frame_animations_for_kept_windows(&keep);
    }

    /// Which stand-ins stand in for a window the user can see.
    fn visible_window_ids(
        &self,
        visible: &[(spool_domain::SpaceId, DisplayInfo)],
    ) -> BTreeSet<LogicalWindowId> {
        visible
            .iter()
            .flat_map(|(space, _)| {
                self.spaces
                    .view(*space)
                    // `window_ids` is chain + floating layer. Reading only the
                    // chain dropped a floating window's stand-in from the
                    // visible set, which unregistered its snapshot worker and
                    // left the cover without a screenshot (Item #170 P1).
                    .map(|view| view.window_ids())
                    .unwrap_or_default()
            })
            .collect()
    }

    pub(in crate::engine_host) fn sync_standin_visibility(
        &mut self,
        visible: &[(spool_domain::SpaceId, DisplayInfo)],
    ) {
        let visible_tiling = self.visible_window_ids(visible);
        self.standins.set_visible_windows(&visible_tiling);
    }

    /// Re-order the presented stand-ins whose windows belong to a visible
    /// Space. macOS may hide `Transient` windows on a Space switch; ordering
    /// them in immediately avoids waiting for the snapshot gate and a fresh
    /// SCK `Ready`.
    pub(in crate::engine_host) fn order_in_visible_standins(&mut self) {
        let visible = match self.visible_spaces() {
            Ok(visible) => visible,
            Err(error) => {
                self.report_error("visible display Spaces unreadable", error);
                return;
            }
        };
        let visible_windows = self.visible_window_ids(&visible);
        self.standins.set_visible_windows(&visible_windows);
        self.standins.order_in_visible_standins(&visible_windows);
    }

    /// Retire a stand-in whose real window moved to another Space and report
    /// the move with a bounded `Notice` so no retire path is silent.
    pub(in crate::engine_host) fn retire_standin_for_space_move(
        &mut self,
        window_id: LogicalWindowId,
        from_space: spool_domain::SpaceId,
        to_space: spool_domain::SpaceId,
    ) {
        self.standins.retire(window_id);
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), self.window_label(window_id).to_string());
        fields.insert("fromSpace".into(), from_space.0.to_string());
        fields.insert("toSpace".into(), to_space.0.to_string());
        fields.insert("reason".into(), "window changed Space".into());
        self.report_standin_space(
            spool_domain::DiagnosticLevel::Notice,
            "stand-in retired; window changed Space",
            fields,
        );
    }

    /// Move a currently presented stand-in directly to `target_space`.
    /// Returns false when the window has no shown stand-in or the platform
    /// move/readback failed, so callers can take their retire fallback.
    pub(in crate::engine_host) fn try_move_standin_to_space(
        &mut self,
        window_id: LogicalWindowId,
        target_space: spool_domain::SpaceId,
        reason: &str,
    ) -> bool {
        if !self.standins.presented_windows().contains(&window_id) {
            return false;
        }
        self.move_standin_for_space_change(window_id, None, target_space, reason)
    }

    /// Try the direct Space move first (ADR-0024 amendment). Success emits one
    /// bounded `Notice` and keeps the stand-in alive; false lets the caller
    /// take its retire + PendingRebuild fallback.
    pub(in crate::engine_host) fn move_standin_for_space_change(
        &mut self,
        window_id: LogicalWindowId,
        from_space: Option<spool_domain::SpaceId>,
        to_space: spool_domain::SpaceId,
        reason: &str,
    ) -> bool {
        if !self.standins.move_standin_to_space(window_id, to_space) {
            return false;
        }
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), self.window_label(window_id).to_string());
        if let Some(from_space) = from_space {
            fields.insert("fromSpace".into(), from_space.0.to_string());
        }
        fields.insert("toSpace".into(), to_space.0.to_string());
        fields.insert("reason".into(), reason.into());
        self.report_standin_space(
            spool_domain::DiagnosticLevel::Notice,
            "stand-in moved to target Space",
            fields,
        );
        true
    }

    pub(in crate::engine_host) fn sync_standin_visibility_from_current_displays(&mut self) {
        if let Ok(visible) = self.visible_spaces() {
            self.sync_standin_visibility(&visible);
        }
    }

    pub(in crate::engine_host) fn forget_windows_from_other_spaces_and_dismiss(
        &mut self,
        window_ids: &[LogicalWindowId],
        keep: spool_domain::SpaceId,
    ) -> bool {
        for window_id in window_ids {
            if self
                .spaces
                .window_space(*window_id)
                .is_some_and(|space| space != keep)
            {
                // Forgotten from its other Space (ADR-0024).
                let was_presented = self.standins.stand_in_rect(*window_id).is_some();
                self.standins.retire(*window_id);
                if was_presented {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), self.window_label(*window_id).to_string());
                    fields.insert("reason".into(), "window moved to another Space".into());
                    fields.insert("space".into(), keep.0.to_string());
                    self.report_standin_space(
                        spool_domain::DiagnosticLevel::Notice,
                        "stand-in retired; window moved to another Space",
                        fields,
                    );
                }
                // Forgotten from its other Space: no frame timeline may write
                // it there.
                if let Some(surface) = self.active_surface(*window_id) {
                    self.forget_frame_animation(surface);
                }
            }
        }
        self.spaces.forget_windows_in_other_spaces(window_ids, keep)
    }
}
