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
    pub(super) fn present_split_handles_for_space(
        &mut self,
        space: spool_domain::SpaceId,
        display: &DisplayInfo,
    ) {
        let placements = if self.space_is_maximizing(space) {
            Vec::new()
        } else {
            self.engine
                .view(space)
                .map(|view| {
                    let tree = view.spine_tree();
                    split_handle_placements(&tree, display.visible_frame)
                })
                .unwrap_or_default()
        };
        self.interaction
            .update_split_handles_for_space(space, &placements);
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
            .engine
            .initialized_spaces()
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

    pub(super) fn refresh_visible_split_handles(&mut self) {
        if !self.engine.effective_tiling_enabled() {
            // Tiling-off and global pauses have no interactive handles, even
            // when an explicit Space command triggers this refresh. The
            // windows stay resident.
            self.slot_handle_hover.clear_context();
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
        self.present_current_interaction_impl();
    }

    pub(super) fn present_current_interaction_from_cache(&mut self) {
        self.present_current_interaction_impl();
    }

    fn present_current_interaction_impl(&mut self) {
        let space = self.engine.current_space();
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
        if !self.engine.effective_tiling_enabled() {
            return;
        }
        if self.slot_drag.is_some() || self.split_handle_drag.is_active() {
            return;
        }
        if self.slot_handle_hover.take_diff_dirty() {
            // Force the next recompute of the visible difference; the machine
            // state survives because a recompute is a geometry fact, not a
            // pointer-context reset.
            self.slot_handle_hover.clear_observed();
        }
        self.slot_handle_hover.advance(now);
        if self.slot_handle_hover.take_verdict_flip() {
            // Verdict flipped (debounced enter completed, exit completed, or
            // the difference emptied): re-deliver the placement so the
            // resident handle hides or shows. The overlay presentation is
            // declarative — the same placement re-delivered with the new
            // verdict reuses the resident layer.
            let Some(mut placement) = self.current_slot_drag_handle_placement() else {
                return;
            };
            self.refresh_slot_handle_visibility(&mut placement);
            placement.revealed = self.slot_handle_hover.presents();
            self.interaction
                .update_slot_drag_handle_for_space(placement.space_id, Some(placement));
        }
    }

    /// Hides the current Space's Slot Drag Handle without destroying it. Other
    /// Spaces keep their own resident handles.
    pub(super) fn hide_slot_drag_handle(&mut self, space: Option<spool_domain::SpaceId>) {
        // A hidden handle has no hover context: the reveal machine resets and
        // the next present recomputes the visible difference from scratch
        // (ADR-0043 §5 — hover is a pointer fact about one placement, never
        // carried across contexts such as a Space switch or a pause).
        self.slot_handle_hover.clear_context();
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
                self.refresh_slot_handle_visibility(&mut placement);
                // The reveal verdict is the daemon's (ADR-0043 §5): the
                // platform layer only executes it. While a gesture owns the
                // pointer the machine is frozen, so the verdict stays what it
                // was at MouseDown — the revealed handle keeps presenting
                // through the drag (ADR-0043 §5 手势优先).
                placement.revealed = self.slot_handle_hover.presents();
                let space = placement.space_id;
                self.interaction
                    .update_slot_drag_handle_for_space(space, Some(placement));
            }
            None => self.hide_slot_drag_handle(current_space),
        }
    }

    /// Computes the Slot Drag Handle's visible difference (ADR-0043 §2) and
    /// fills it into the placement delivered to the interaction port.
    ///
    /// The recomputation is trigger-driven, never polled: it runs when the
    /// placement geometry changed or a window-stack trigger marked the
    /// difference dirty (window appear/disappear/move facts, the session
    /// window poll, a completed layout pass). Between triggers the cached
    /// difference is reused — the ADR accepts that a stack change is at most
    /// one event ahead of the recompute, and click correctness never depends
    /// on it (`PointerOrigin::Local` + the input shape decide that).
    fn refresh_slot_handle_visibility(
        &mut self,
        placement: &mut spool_domain::SlotDragHandlePlacement,
    ) {
        if !self.slot_handle_hover.needs_recompute(placement) {
            placement.visible_rects = self.slot_handle_hover.visible_rects().to_vec();
            return;
        }
        match self.slot_handle_visible_rects(placement.handle_rect) {
            Some(rects) => {
                // An unreadable pointer reads as outside: without a pointer
                // fact the machine fails closed to hidden.
                let pointer_inside = self
                    .desktop
                    .pointer_location()
                    .map(|point| rects.iter().any(|rect| rect.contains(point)))
                    .unwrap_or(false);
                self.slot_handle_hover
                    .adopt_region(rects, pointer_inside, Instant::now());
                self.slot_handle_hover.observe_placement(placement);
                self.slot_handle_hover.clear_unreadable_episode();
            }
            None => {
                // The window-stack enumeration is unreadable: the old
                // difference must not survive silently. Fail closed to an
                // empty difference and diagnose once per outage episode.
                if !self.slot_handle_hover.unreadable_reported() {
                    self.slot_handle_hover.mark_unreadable_reported();
                    self.report_error(
                        "slot drag handle visibility unreadable",
                        "the WindowServer hit-test order could not be read; \
                         the handle's visible difference is cleared until the \
                         next successful recompute"
                            .into(),
                    );
                }
                self.slot_handle_hover
                    .adopt_region(Vec::new(), false, Instant::now());
            }
        }
        placement.visible_rects = self.slot_handle_hover.visible_rects().to_vec();
    }

    /// The handle pixels the current window stack leaves visible: the hit
    /// rect minus every occluding window above the carrier (ADR-0043 §2).
    /// `None` means the enumeration itself was unreadable.
    fn slot_handle_visible_rects(&self, hit_rect: Rect) -> Option<Vec<Rect>> {
        let windows = self.desktop.window_hit_test_order().ok()?;
        let own_process = spool_domain::ProcessId(std::process::id() as i32);
        let occluders = windows
            .iter()
            .filter(|window| occludes_slot_handle(window, own_process))
            .filter_map(|window| window.cg_bounds)
            .filter(|bounds| bounds.intersects(hit_rect))
            .collect::<Vec<_>>();
        Some(spool_domain::visible_rect_difference(hit_rect, &occluders))
    }
}
