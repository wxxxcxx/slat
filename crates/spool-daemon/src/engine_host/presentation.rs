use super::*;

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Present one Space's Split Handles from its current spine tree. While the
    /// Space maximizes the placement list is empty, which retracts the layers
    /// without destroying the resident Underlay panel (ADR-0028).
    ///
    /// Each placement carries the divider state the hover presenter holds for
    /// it (`.scratch/split-divider/spec.md`): the daemon is the only place that
    /// knows the pointer verdict, so the platform paints what it is handed.
    pub(super) fn present_split_handles_for_space(
        &mut self,
        space: spool_domain::SpaceId,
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
        self.interaction
            .update_split_handles_for_space(space, &placements);
    }

    /// Delivers `placements` for `space` with each divider's painted state
    /// stamped from the hover presenter. Every delivery path funnels through
    /// here so a line never presents with a stale state.
    pub(in crate::engine_host) fn present_split_handles_with_divider_state(
        &mut self,
        space: spool_domain::SpaceId,
        placements: &[spool_domain::SplitHandlePlacement],
    ) {
        let mut stamped = placements.to_vec();
        self.stamp_divider_states(space, &mut stamped);
        self.interaction
            .update_split_handles_for_space(space, &stamped);
    }

    /// Stamps the presenter's verdict onto placements of the current Space.
    /// Another Space's dividers are carried on that Space's Overlay while the
    /// pointer is elsewhere: they present `Idle`, keep no hover and carry no
    /// visible pixel, so they never install an input shape.
    fn stamp_divider_states(
        &self,
        space: spool_domain::SpaceId,
        placements: &mut [spool_domain::SplitHandlePlacement],
    ) {
        let current = self.spaces.current_space() == Some(space);
        for placement in placements.iter_mut() {
            placement.state = if current {
                self.split_divider_presenter.state_for(placement)
            } else {
                spool_domain::SplitDividerState::Idle
            };
            placement.visible_rects = if current {
                self.split_divider_presenter.visible_rects_for(placement)
            } else {
                Vec::new()
            };
        }
    }

    pub(super) fn present_visible_space_handles(
        &mut self,
        visible: &[(spool_domain::SpaceId, DisplayInfo)],
    ) {
        for (space, display) in visible {
            // A native fullscreen Space takes no split handles: Spool does not
            // tile it (spec §6.1/§6.2), so a handle there would be an
            // interactive surface for a layout that does not exist. This is a
            // presentation-only skip; the gesture cleanup and stand-in paths
            // keep their existing Visible Space semantics.
            if spool_domain::current_space_is_fullscreen(display) {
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
        self.interaction.retain_split_handle_spaces(&known_spaces);
        self.backdrop.retain_spaces(&known_spaces);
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
        self.cancel_all_pointer_interactions();
        self.reset_standin_controls();
        self.slot_handle_presenter.clear_context();
        self.split_divider_presenter.reset();
        self.interaction.clear_interaction_presentation();
        self.standins.dismiss_all();
        self.clear_standin_space_rebuilds();
        self.backdrop.present(None, &[]);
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
            self.slot_handle_presenter.clear_context();
            self.split_divider_presenter.reset();
            self.interaction.clear_interaction_presentation();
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
                .and_then(|displays| spool_domain::owner_display(&displays, space).cloned())
        });
        if let (Some(space), Some(display)) = (space, display) {
            self.present_split_handles_for_space(space, &display);
        }
        self.present_backdrop();
    }

    /// The Slot Drag Handle's reveal machine advance + trigger consumption on
    /// the engine-loop boundary (ADR-0043 §5).
    ///
    /// The recompute triggers (window-stack facts, the session-window poll, a
    /// completed layout pass) only mark the difference dirty; this method is
    /// where the mark is consumed — the next present recomputes it. The
    /// machine itself advances through its debounce deadlines here, and a
    /// verdict flip re-delivers the current placement so the resident Overlay
    /// handle's visibility follows the machine (ADR-0043, ticket 02: the
    /// carrier is the Floating Overlay; the reveal verdict rides the
    /// placement's `revealed` flag).
    pub(super) fn advance_slot_handle_hover(&mut self, now: Instant) {
        if !self.facts.effective_tiling_enabled() {
            return;
        }
        if self.slot_drag.is_some() || self.split_handle_drag.is_active() {
            return;
        }
        // A window can slide under a resting pointer, or leave from under it,
        // without a pointer event: re-resolve the hovered Slot here so the
        // handle follows the window the pointer really is over (ticket 142).
        if let Ok(point) = self.desktop.pointer_location() {
            // A window can slide under a resting pointer: the switch re-delivers
            // the new Slot's bar here, exactly as the MouseMoved path does.
            let switched = self.refresh_slot_handle_hovered(point);
            if switched {
                self.represent_slot_handle_for_hover();
            }
        }
        if self.slot_handle_presenter.advance(now) {
            // Verdict flipped (debounced enter completed, exit completed, or
            // the difference emptied): re-deliver the placement so the
            // resident handle hides or shows. The overlay presentation is
            // declarative — the same placement re-delivered with the new
            // verdict reuses the resident layer.
            let Some(mut placement) = self.current_slot_drag_handle_placement() else {
                return;
            };
            self.slot_handle_presenter
                .refresh(&mut placement, &self.desktop, Instant::now());
            self.interaction
                .update_slot_drag_handle_for_space(placement.space_id, Some(placement));
        }
    }

    /// The hovered Slot changed: retract the old Slot's hover context and
    /// deliver the new Slot's bar (ADR-0043 §5, ticket 142).
    ///
    /// The reveal machine is per-placement — `PlacementIdentity` — so the old
    /// Slot's verdict cannot survive into the new geometry. Clearing resets
    /// it, and the pointer fact is re-established on the very next
    /// `pointer_moved`, which gives the new bar its 0 ms enter immediately
    /// instead of waiting for the exit debounce of the old one.
    pub(super) fn represent_slot_handle_for_hover(&mut self) {
        self.slot_handle_presenter.clear_context();
        let Some(placement) = self.current_slot_drag_handle_placement() else {
            return;
        };
        self.present_slot_drag_handle(Some(placement.space_id), Some(placement));
    }

    /// The Split Divider's hover advance on the engine-loop boundary.
    ///
    /// A recompute trigger (window-stack fact, the session-window poll, a
    /// completed layout pass) marks the occluder list stale; this is where the
    /// mark is consumed, the last pointer point is judged against the fresh
    /// stack — a window can slide over the seam under a resting pointer — dead
    /// dividers are pruned, and the exit deadlines advance. A changed verdict
    /// re-delivers the handles so the painted alpha follows.
    pub(super) fn advance_split_divider_hover(&mut self, now: Instant) {
        if !self.facts.effective_tiling_enabled() {
            return;
        }
        let Some(space) = self.spaces.current_space() else {
            return;
        };
        // Only a judged point needs placements. Until the pointer has been
        // judged the tick has nothing to re-judge, and enumerating displays
        // here would put a display read on every idle engine iteration.
        let placements = self
            .split_divider_presenter
            .needs_placements()
            .then(|| self.current_split_handle_placements());
        // While a verdict exists and no drag owns the pointer, re-read where
        // the pointer actually is: a `MouseMoved` that never arrived must not
        // pin a hovered line on screen forever. The machine ignores a repeat
        // verdict, so the exit debounce still runs from the first "outside".
        let fresh_point = (self.split_divider_presenter.has_state()
            && !self.split_handle_drag.is_active())
        .then(|| self.desktop.pointer_location().ok())
        .flatten();
        let update = self.split_divider_presenter.tick(
            space,
            placements.as_deref(),
            fresh_point,
            &self.desktop,
            now,
        );
        self.report_divider_unreadable(update.unreadable_episode_started);
        if update.changed
            && let Some(placements) = placements
        {
            self.present_split_handles_with_divider_state(space, &placements);
        }
    }

    /// One diagnostic per unreadable-stack episode: every divider hides at once
    /// and the user must be able to see why nothing reveals.
    pub(in crate::engine_host) fn report_divider_unreadable(&self, started: bool) {
        if !started {
            return;
        }
        self.report_error(
            "split divider visibility unreadable",
            "the WindowServer hit-test order could not be read; every Split Divider \
             hides until the next successful read"
                .into(),
        );
    }

    /// Hides the current Space's Slot Drag Handle without destroying it. Other
    /// Spaces keep their own resident handles.
    pub(super) fn hide_slot_drag_handle(&mut self, space: Option<spool_domain::SpaceId>) {
        // A hidden handle has no hover context: the reveal machine resets and
        // the next present recomputes the visible difference from scratch
        // (ADR-0043 §5 — hover is a pointer fact about one placement, never
        // carried across contexts such as a Space switch or a pause).
        self.slot_handle_presenter.clear_context();
        if let Some(space) = space {
            self.interaction
                .update_slot_drag_handle_for_space(space, None);
        }
    }

    pub(super) fn present_slot_drag_handle(
        &mut self,
        current_space: Option<spool_domain::SpaceId>,
        placement: Option<spool_domain::SlotDragHandlePlacement>,
    ) {
        match placement {
            Some(mut placement) => {
                let outcome = self.slot_handle_presenter.refresh(
                    &mut placement,
                    &self.desktop,
                    Instant::now(),
                );
                if outcome == hover::HandleRead::UnreadableEpisodeStarted {
                    self.report_error(
                        "slot drag handle visibility unreadable",
                        "the WindowServer hit-test order could not be read; \
                         the handle's visible difference is cleared until the \
                         next successful recompute"
                            .into(),
                    );
                }
                let space = placement.space_id;
                self.interaction
                    .update_slot_drag_handle_for_space(space, Some(placement));
            }
            None => self.hide_slot_drag_handle(current_space),
        }
    }
}
