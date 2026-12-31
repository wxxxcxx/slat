use super::*;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    #[cfg(debug_assertions)]
    pub(crate) fn seed_focus_tree_for_e2e(&mut self) {
        let Some(display) = self.target_display() else {
            // No display means no fixture tree, so the fake desktop has no
            // focus to report either. Install that answer anyway: `status`
            // then reports `null` instead of silently reading the real desktop
            // under a fixture that failed to seed.
            self.install_e2e_focus_answer(None);
            return;
        };
        if let Some(space) = self.read_active_space() {
            self.spaces.ensure_space(space);
            self.spaces.switch_space(space);
        }
        let seeded = [
            self.resolve_surface_unowned(WindowId(1)),
            self.resolve_surface_unowned(WindowId(2)),
            self.resolve_surface_unowned(WindowId(3)),
        ];
        self.facts
            .retile(&mut self.spaces, &seeded, display.visible_frame);
        self.present_backdrop();
        let placements = self
            .spaces
            .current_view()
            .map(|view| {
                let tree = view.spine_tree();
                split_handle_placements(&tree, display.visible_frame)
            })
            .unwrap_or_default();
        if let Some(space) = self.spaces.current_space() {
            self.presentation_port
                .sync_split_handles(space, &placements);
        }
        // The fixture's desktop is the only focus source here: desktop IO is
        // off, so no focus command can activate anything on the real desktop.
        // It reports the window the retile put at the head of the chain, the
        // way a real desktop reports the window the user is looking at.
        let focused = self
            .spaces
            .current_view()
            .and_then(|view| view.window_chain().window_ids().first().copied());
        self.install_e2e_focus_answer(focused.and_then(|logical| self.active_surface(logical)));
    }

    #[cfg(debug_assertions)]
    pub(crate) fn seed_floating_tree_for_e2e(&mut self) {
        let Some(display) = self.target_display() else {
            self.install_e2e_focus_answer(None);
            return;
        };
        if let Some(space) = self.read_active_space() {
            self.spaces.ensure_space(space);
            self.spaces.switch_space(space);
        }
        let tiling = [
            self.resolve_surface_unowned(WindowId(1)),
            self.resolve_surface_unowned(WindowId(2)),
        ];
        self.spaces.retile(&tiling, display.visible_frame);
        let floating_101 = self.resolve_surface_unowned(WindowId(101));
        let floating_102 = self.resolve_surface_unowned(WindowId(102));
        self.spaces.add_floating_window(floating_101);
        self.spaces.add_floating_window(floating_102);
        self.spaces.focus_floating_window(floating_102);
        self.present_backdrop();
        // Same fixture rule as the focus tree: the fake desktop reports the
        // floating window the seed just touched as most recently used.
        let focused = self.spaces.current_view().and_then(|view| {
            view.floating_layer()
                .entry_point()
                .or_else(|| view.window_chain().window_ids().first().copied())
        });
        self.install_e2e_focus_answer(focused.and_then(|logical| self.active_surface(logical)));
    }

    /// Start answering the live focus read from `window_id` instead of from the
    /// real desktop, and declare the fixture's own windows the engine's
    /// desktop. Only the fixtures call this, so only they have an answer.
    #[cfg(debug_assertions)]
    fn install_e2e_focus_answer(&mut self, window_id: Option<WindowId>) {
        self.e2e_live_focused_window = Some(window_id);
    }

    /// Whether a fixture's fake desktop owns the managed windows.
    ///
    /// The seeded tree exists only in the model, so the real WindowServer does
    /// not list it; reads that judge those windows must not run.
    #[cfg(debug_assertions)]
    pub(in crate::engine_host) fn e2e_fake_desktop(&self) -> bool {
        self.e2e_live_focused_window.is_some()
    }

    /// The e2e fake desktop's live focus answer, or `None` when this engine
    /// reads the real system.
    #[cfg(debug_assertions)]
    pub(in crate::engine_host) fn e2e_live_focus_answer(&self) -> Option<Option<WindowId>> {
        self.e2e_live_focused_window
    }

    /// Record what the e2e fake desktop reports as focused: every focus command
    /// that activates a target (real activation is skipped while desktop IO is
    /// disabled).
    ///
    /// A no-op until a fixture seeded an answer: without one this engine reads
    /// the real desktop, so there is no fixture fact to update.
    #[cfg(debug_assertions)]
    pub(in crate::engine_host) fn note_e2e_live_focus(&mut self, window_id: Option<WindowId>) {
        if self.e2e_live_focused_window.is_some() {
            self.e2e_live_focused_window = Some(window_id);
        }
    }

    /// Test seam: make the fake desktop answer the live focus read.
    #[cfg(all(test, debug_assertions))]
    pub(in crate::engine_host) fn install_e2e_focus_answer_for_test(
        &mut self,
        window_id: Option<WindowId>,
    ) {
        self.install_e2e_focus_answer(window_id);
    }

    #[cfg(debug_assertions)]
    pub(crate) fn set_e2e_geometry_outcomes(
        &mut self,
        outcomes: impl IntoIterator<Item = GeometryOutcome>,
    ) {
        self.e2e_geometry_outcomes = outcomes.into_iter().collect();
    }

    #[cfg(debug_assertions)]
    pub(crate) fn disable_desktop_io_for_e2e(&mut self) {
        self.desktop_io_enabled = false;
    }

    #[cfg(debug_assertions)]
    pub(crate) fn seed_restore_probe_windows(&mut self, window_ids: &[WindowId]) {
        let Some(display) = self.target_display() else {
            return;
        };
        self.standins.start();
        self.pointer.start();
        if let Some(space) = self.read_active_space() {
            self.spaces.ensure_space(space);
            self.spaces.switch_space(space);
        }
        // The seed is the one admission point that runs before any window
        // facts are in the model, so it has to read them here. A window the
        // facts say cannot be tiled belongs in the Floating Layer from the
        // first read; seeding it into a Slot is what let the Window Chain
        // change length mid-case (RM-RECON-001). A window whose facts stay
        // unreadable keeps the historical chain seed: ADR-0032 says a failed
        // read is not a decision, and the reconcile corrects it once readable.
        let (tiling, floating) = self.split_seed_windows_by_tiling_eligibility(window_ids);
        let tiling_logical = tiling
            .iter()
            .map(|window_id| self.resolve_surface_unowned(*window_id))
            .collect::<Vec<_>>();
        self.facts
            .insert_dwindle(&mut self.spaces, &tiling_logical, display.visible_frame);
        if let Some(space) = self.spaces.current_space() {
            for window_id in floating {
                let logical = self.resolve_surface_unowned(window_id);
                self.spaces.insert_floating_into_space(space, logical);
            }
        }
    }

    /// Split a probe seed into chain members and Floating Layer members.
    ///
    /// Only a readable fact can demote a window: a missing read is not a
    /// window saying it cannot tile (ADR-0032), so it keeps the chain seed the
    /// probe's fixture was built around.
    #[cfg(debug_assertions)]
    fn split_seed_windows_by_tiling_eligibility(
        &self,
        window_ids: &[WindowId],
    ) -> (Vec<WindowId>, Vec<WindowId>) {
        let mut tiling = Vec::new();
        let mut floating = Vec::new();
        for window_id in window_ids {
            let eligible = match self.desktop.live_window(*window_id) {
                Ok(Some(live)) if live.has_accessibility_facts() => live.is_tiling_eligible(),
                Ok(Some(_)) | Ok(None) | Err(_) => true,
            };
            if eligible {
                tiling.push(*window_id);
            } else {
                floating.push(*window_id);
            }
        }
        (tiling, floating)
    }

    #[cfg(debug_assertions)]
    pub(crate) fn seed_restore_probe_window_in_space(
        &mut self,
        space: slat_platform_api::legacy::SpaceId,
        window_id: WindowId,
    ) {
        let Some(display) = self.target_display() else {
            return;
        };
        self.spaces.ensure_space(space);
        // Same admission rule as the boot seed: an exact Space seed names a
        // window before facts exist, so it reads them here instead of giving a
        // Slot to a window that can never be tiled.
        let (tiling, floating) = self.split_seed_windows_by_tiling_eligibility(&[window_id]);
        for window_id in tiling {
            let logical = self.resolve_surface_unowned(window_id);
            self.spaces
                .insert_into_space(space, logical, display.visible_frame, FocusOwner::None);
        }
        for window_id in floating {
            let logical = self.resolve_surface_unowned(window_id);
            self.spaces.insert_floating_into_space(space, logical);
        }
    }

    pub(super) fn retile_and_apply(&mut self) {
        if !self.facts.effective_tiling_enabled() || !self.desktop_io_enabled || e2e_empty_desktop()
        {
            return;
        }
        self.sync_visible_spaces(true);
    }
}
