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
            self.slot_handle_presenter.clear_context();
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
        let focus_owner = view.focus_owner();
        let hovered = self.slot_handle_hovered();
        // Maximize keeps the target focused but parks every neighbour, so the
        // Slot Drag Handle would still point at the target's old Slot inside a
        // layout the screen no longer shows. Retract it for the maximizing
        // Space; the next present after exit derives it from the restored tree.
        let slot_drag_handle = current_space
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

        let split_resize = self.spaces.current_space().and_then(|space| {
            if self.split_handle_drag.space_id() != Some(space) || self.space_is_maximizing(space) {
                return None;
            }
            let placements = split_handle_placements(&tree, display.visible_frame);
            self.split_handle_drag
                .current_placement(&placements)
                .map(|placement| placement.parent_rect)
        });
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
            focus: focus_owner.tiling_window_id(),
            maximized,
            drag_source,
            drag_targets,
            drag_target_active,
            split_resize,
        };
        let surfaces = backdrop_surfaces(
            &tree,
            display.visible_frame,
            // The maximized border lives in the ring: its layer is the window
            // frame expanded by the ring, which is exactly `visible_frame`.
            display.visible_frame,
            &self.backdrop_presentation,
            &candidates,
        );
        let surfaces = self.visible_backdrop_surfaces(surfaces, &display);
        self.backdrop.present(current_space, &surfaces);
    }

    /// A band surface is invisible when its own window covers the visible
    /// frame or is in native full screen. `maximized` and the drag states are
    /// exempt: `maximized` draws its border in the ring the covering window
    /// leaves uncovered, and a drag outline stays a transient Overlay layer,
    /// so both surfaces must reach their presenter.
    fn visible_backdrop_surfaces(
        &self,
        surfaces: Vec<BackdropSurface>,
        display: &DisplayInfo,
    ) -> Vec<BackdropSurface> {
        surfaces
            .into_iter()
            .filter(|surface| {
                if surface.state == BackdropState::Maximized || surface.state.is_drag() {
                    return true;
                }
                let Some(window_id) = surface_window(surface) else {
                    return true;
                };
                let covers_screen = |frame: Rect| {
                    frame.size.width >= display.visible_frame.size.width - 10.0
                        && frame.size.height >= display.visible_frame.size.height - 10.0
                };
                match self.desktop.latest_window_fact(window_id) {
                    Some(fact) => !(fact.is_full_screen || fact.frame.is_some_and(covers_screen)),
                    None => true,
                }
            })
            .collect()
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
            self.slot_handle_presenter.mark_diff_dirty();
            self.split_divider_presenter.mark_diff_dirty();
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
        let keep = self
            .spaces
            .tiling_window_ids()
            .into_iter()
            .collect::<BTreeSet<_>>();
        self.standins.retain_presented(&keep);
        // A window the reconcile no longer manages (application terminated or
        // hidden without a per-window fact) must not keep a timeline alive to
        // re-present a dismissed cover (ticket 06).
        self.cancel_transitions_not_kept(&keep);
        // A window the reconcile no longer manages is not written again by
        // spool, staged size leg included (Item #145 ticket 2).
        self.retain_staged_animated_for_kept_windows(&keep);
    }

    /// Which stand-ins stand in for a window the user can see.
    pub(in crate::engine_host) fn sync_standin_visibility(
        &mut self,
        visible: &[(spool_domain::SpaceId, DisplayInfo)],
    ) {
        let visible_tiling = visible
            .iter()
            .flat_map(|(space, _)| {
                self.spaces
                    .view(*space)
                    .map(|view| view.window_chain().window_ids())
                    .unwrap_or_default()
            })
            .collect::<BTreeSet<_>>();
        self.standins.set_visible_windows(&visible_tiling);
    }

    pub(in crate::engine_host) fn sync_standin_visibility_from_current_displays(&mut self) {
        if let Ok(visible) = self.visible_spaces() {
            self.sync_standin_visibility(&visible);
        }
    }

    pub(in crate::engine_host) fn forget_windows_from_other_spaces_and_dismiss(
        &mut self,
        window_ids: &[WindowId],
        keep: spool_domain::SpaceId,
    ) -> bool {
        for window_id in window_ids {
            if self
                .spaces
                .window_space(*window_id)
                .is_some_and(|space| space != keep)
            {
                self.standins.dismiss(*window_id);
                // Forgotten from its other Space: no staged size leg may
                // write it there (Item #145 ticket 2).
                self.pending_animated_size_stages.remove(window_id);
            }
        }
        self.spaces.forget_windows_in_other_spaces(window_ids, keep)
    }
}
