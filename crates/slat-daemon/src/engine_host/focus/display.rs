use super::*;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    pub(crate) fn focus_display_target(&mut self, target: DisplayTarget) -> DisplayFocusOutcome {
        let outcome = self.focus_display_target_inner(target);
        self.announce_display_focus_outcome(outcome)
    }

    fn focus_display_target_inner(&mut self, target: DisplayTarget) -> DisplayFocusOutcome {
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("display inventory unreadable", error.to_string());
                return DisplayFocusOutcome::Failed;
            }
        };
        let Some(focus_display) = self.focus_display(&displays) else {
            return DisplayFocusOutcome::Failed;
        };
        let target_display = match &target {
            DisplayTarget::Direction(_) => {
                let Some(display) = resolve_display_target(&displays, &focus_display.id, &target)
                else {
                    return DisplayFocusOutcome::NoNeighbour;
                };
                display
            }
            DisplayTarget::Id(display_id) => {
                let Some(display) = displays.iter().find(|display| &display.id == display_id)
                else {
                    return DisplayFocusOutcome::Failed;
                };
                display.clone()
            }
        };
        if target_display.id == focus_display.id {
            return DisplayFocusOutcome::Noop;
        }
        // A display showing a native fullscreen Space has no managed window to
        // activate and no tiled Space to point the engine at (spec §6.4). It
        // gets the §3.4 pointer-only answer: move the pointer to the display's
        // centre and leave both displays' visible Spaces and the engine's
        // current Space untouched, so directional navigation cannot land in a
        // Space Slat does not take over.
        if slat_platform_api::legacy::current_space_is_fullscreen(&target_display) {
            if let Err(outcome) = self.warp_pointer_to_display_center(&target_display) {
                return outcome;
            }
            self.focus_guard.focus_display_id = Some(target_display.id.clone());
            self.refresh_visible_split_handles();
            self.retain_managed_standins();
            self.sync_standin_visibility_from_current_displays();
            return DisplayFocusOutcome::Focused;
        }
        let Some(target_space) = target_display.current_space else {
            // Guessing a Space here would point the engine at a desktop the
            // user is not looking at. Report the unreadable fact and stop
            // (ticket 04: an unreadable target Space is an explicit failure).
            self.report_error(
                "display focus target Space unreadable",
                format!(
                    "display {} reports no current Space; refusing to guess one",
                    target_display.id.0
                ),
            );
            return DisplayFocusOutcome::Failed;
        };
        let candidates = match self.focus_display_candidates(&target_display, target_space) {
            Ok(windows) => windows,
            Err(error) => {
                self.report_error("display focus windows unreadable", error);
                return DisplayFocusOutcome::Failed;
            }
        };
        let mut activation_window = None;
        let mut attempted_windows = BTreeSet::new();
        let mut vanished_windows = BTreeSet::new();
        for window in &candidates {
            let candidate = window.id();
            if !attempted_windows.insert(candidate) {
                continue;
            }
            if !self.verify_window_in_confirmed_space(
                candidate,
                target_space,
                "display focus activation refused",
            ) {
                continue;
            }
            match self.writer.activate(candidate) {
                Ok(()) => {
                    activation_window = Some(candidate);
                    break;
                }
                Err(WindowWriteError::WindowNotFound(_)) => {
                    vanished_windows.insert(candidate);
                }
                Err(error) => {
                    self.report_window_error(
                        "display focus activation refused",
                        candidate,
                        error.to_string(),
                    );
                    return DisplayFocusOutcome::Failed;
                }
            }
        }
        if activation_window.is_none()
            && let Err(outcome) = self.warp_pointer_to_display_center(&target_display)
        {
            return outcome;
        }

        self.spaces.ensure_space(target_space);
        self.spaces.switch_space(target_space);
        for window_id in &vanished_windows {
            if let Some(logical) = self.logical_for_surface(*window_id) {
                self.spaces.remove_from_space(target_space, logical);
            }
        }
        let live_candidates = candidates
            .iter()
            .filter(|window| !vanished_windows.contains(&window.id()))
            .cloned()
            .collect::<Vec<_>>();
        self.adopt_focus_display_candidates(target_space, &target_display, &live_candidates);
        // `activation_window` was just activated, so the caller's own target
        // is what this step presents; the engine records no focus and the
        // `FocusChanged` the activation produces carries the fact later.
        self.focus_guard.focus_display_id = Some(target_display.id.clone());
        self.apply_layout_for(
            &target_display,
            slat_platform_api::legacy::PassOrigin::Background,
        );
        self.refresh_visible_split_handles();
        self.retain_managed_standins();
        self.sync_standin_visibility_from_current_displays();
        // The focus landed on the target display: the name tells the user
        // which screen now has it (spec scene 6). A native fullscreen target
        // returns above: it has no Slat panel to draw on.
        self.announce_display_toast(&target_display, displays.len() > 1);
        DisplayFocusOutcome::Focused
    }

    /// The §3.4 pointer-only answer for a display with no window to activate.
    ///
    /// Moves the pointer to the display's visible-frame centre and records the
    /// system focus fact so the next reconcile can keep the engine on the Space
    /// the user is actually looking at. Writes no window and switches no Space.
    fn warp_pointer_to_display_center(
        &mut self,
        display: &DisplayInfo,
    ) -> Result<(), DisplayFocusOutcome> {
        let center = slat_platform_api::legacy::Point::new(
            display.visible_frame.origin.x + display.visible_frame.size.width / 2.0,
            display.visible_frame.origin.y + display.visible_frame.size.height / 2.0,
        );
        if let Err(error) = self.desktop.warp_pointer(center) {
            self.report_error("pointer move refused", error.to_string());
            return Err(DisplayFocusOutcome::Failed);
        }
        // The pointer move is the whole gesture: this command needs no Focus
        // Owner, records none, and suppresses nothing.
        Ok(())
    }

    /// The display `status` reports as the current focus display (spec §3.5).
    ///
    /// `None` only when the display inventory itself is unreadable; an
    /// unreadable focus window resolves through the documented fallback chain
    /// instead of being reported as a display it is not.
    pub(crate) fn current_focus_display_id(&self) -> Option<DisplayId> {
        let displays = self.desktop.displays().ok()?;
        self.focus_display(&displays).map(|display| display.id)
    }

    pub(in crate::engine_host) fn focus_display(
        &self,
        displays: &[DisplayInfo],
    ) -> Option<DisplayInfo> {
        // The last focus event names the window whose live Space answers
        // first. Resolving it against the current Space would substitute an
        // entry-point window the system never focused.
        let focused_spaces = self
            .focus_event()
            .and_then(|logical| self.active_surface(logical))
            .and_then(|window_id| self.desktop.spaces_of_window(window_id).ok().flatten());
        // One chain, in the spec §3.5 order: the focused window's live Space,
        // the last focus display, the system active display, the inventory
        // head. `slat_platform_api::legacy::focus_display` owns it so display focus, Space
        // index/step resolution and window rules all agree on the answer.
        slat_platform_api::legacy::focus_display(
            displays,
            focused_spaces.as_deref(),
            self.focus_guard.focus_display_id.as_ref(),
        )
        .cloned()
    }

    fn adopt_focus_display_candidates(
        &mut self,
        space: slat_platform_api::legacy::SpaceId,
        display: &DisplayInfo,
        candidates: &[slat_platform_api::legacy::LiveWindow],
    ) {
        self.apply_window_rules(display);
        let logical_candidates = candidates
            .iter()
            .map(|live| self.resolve_surface(live.id(), live.window.pid))
            .collect::<Vec<_>>();
        self.forget_windows_from_other_spaces_and_dismiss(&logical_candidates, space);
        let focus = self.spaces.focus_in_space(space, self.focus_event());
        let encoded = candidates
            .iter()
            .filter_map(|live| self.encoded_live_window(live))
            .collect::<Vec<_>>();
        let reconciled = self.facts.reconcile_live_windows(
            &mut self.spaces,
            &encoded,
            display.visible_frame,
            focus,
        );
        self.activate_restored_windows(reconciled);
    }

    fn focus_display_candidates(
        &self,
        display: &DisplayInfo,
        space: slat_platform_api::legacy::SpaceId,
    ) -> Result<Vec<slat_platform_api::legacy::LiveWindow>, String> {
        self.display_live_windows(display, Some(space), true)
    }

    pub(in crate::engine_host) fn target_display(&self) -> Option<DisplayInfo> {
        match self.desktop.displays() {
            Ok(displays) => self.target_display_in(&displays),
            Err(error) => {
                self.report_error("active display unreadable", error.to_string());
                None
            }
        }
    }

    /// `target_display` over an inventory the caller already read, so a caller
    /// that needs the displays for its own purposes shares one read with it.
    pub(in crate::engine_host) fn target_display_in(
        &self,
        displays: &[DisplayInfo],
    ) -> Option<DisplayInfo> {
        let current_space = self.spaces.current_space();
        let target = current_space
            .and_then(|space| slat_platform_api::legacy::owner_display(displays, space))
            .or_else(|| displays.iter().find(|display| display.is_active))
            .or_else(|| displays.first())
            .cloned();
        if target.is_none() {
            self.report_error(
                "active display unreadable",
                "display inventory was empty".into(),
            );
        }
        target
    }
}
