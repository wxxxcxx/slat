use super::*;

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    #[cfg(debug_assertions)]
    pub(crate) fn seed_focus_tree_for_e2e(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        if let Some(space) = self.read_active_space() {
            self.spaces.ensure_space(space);
            self.spaces.switch_space(space);
        }
        self.facts.retile(
            &mut self.spaces,
            &[WindowId(1), WindowId(2), WindowId(3)],
            display.visible_frame,
        );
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
            self.interaction
                .update_split_handles_for_space(space, &placements);
        }
    }

    #[cfg(debug_assertions)]
    pub(crate) fn seed_floating_tree_for_e2e(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        if let Some(space) = self.read_active_space() {
            self.spaces.ensure_space(space);
            self.spaces.switch_space(space);
        }
        self.spaces
            .retile(&[WindowId(1), WindowId(2)], display.visible_frame);
        self.spaces.add_floating_window(WindowId(101));
        self.spaces.add_floating_window(WindowId(102));
        self.spaces.focus_floating_window(WindowId(102));
        self.present_backdrop();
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
        self.facts
            .insert_dwindle(&mut self.spaces, &tiling, display.visible_frame);
        if let Some(space) = self.spaces.current_space() {
            for window_id in floating {
                self.spaces.insert_floating_into_space(space, window_id);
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
        space: spool_domain::SpaceId,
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
            self.spaces.insert_into_space(
                space,
                window_id,
                display.visible_frame,
                FocusOwner::None,
            );
        }
        for window_id in floating {
            self.spaces.insert_floating_into_space(space, window_id);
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
