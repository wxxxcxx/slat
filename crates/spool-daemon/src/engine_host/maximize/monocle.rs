//! Monocle: the per-Known-Space display mode the Maximize hotkey toggles
//! (ADR-0023 2026-12-06 Amendment).
//!
//! The mode keeps the Space's transient Maximize record alive while the focus
//! moves: the target follows the focus event trace, a handoff rewrites only the
//! outgoing and incoming windows, and a focus with no maximizable window
//! restores the ordinary layout without ending the mode. Only the visible Space
//! evaluates; a standard window is a target whether it sits in the Window Chain
//! or the Floating Layer, and a non-standard one freezes the layout.

use super::lifecycle::MaximizeExitAttempt;
use super::*;

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Tiling-off retires the mode everywhere: every Space's active maximize
    /// exits and every flag is dropped. The tiling toggle already restores the
    /// parked windows itself; the exit here is what puts a maximized target
    /// back into its slot before the tree stops being laid out.
    pub(in crate::engine_host) fn close_monocle_modes(&mut self) {
        for (space, attempt) in self.exit_maximize_in_all_spaces() {
            match attempt {
                MaximizeExitAttempt::Exited | MaximizeExitAttempt::NothingToExit => {}
                MaximizeExitAttempt::Deferred(reason) => self.report_error(
                    "maximize exit deferred on tiling-off",
                    format!("Space #{}: {reason}", space.0),
                ),
            }
        }
        self.spaces.clear_all_monocle();
        self.maximize_exits.pending_spaces.clear();
        self.maximize_exits.reported_failures.clear();
    }

    /// The Maximize hotkey. It toggles Monocle for the Space the user is
    /// looking at; it no longer maximizes one pinned window.
    pub(crate) fn execute_maximize(&mut self) -> EngineCommandResult {
        if self.floating_geometry_settling
            || !self.desktop_io_enabled
            || !self.facts.effective_tiling_enabled()
        {
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            };
        }
        let Some(space) = self.spaces.current_space() else {
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            };
        };
        if self.spaces.is_monocle_in_space(space) {
            return self.toggle_monocle_off(space);
        }
        self.spaces.set_monocle_in_space(space, true);
        // The flag alone moves nothing: the target rule decides the first
        // target from the same focus trace every later change uses.
        self.evaluate_monocle_for_space(space);
        EngineCommandResult::Maximized {
            outcome: MaximizeOutcome::Entered,
        }
    }

    /// Turn the mode off and end the active maximize with it.
    ///
    /// The mode really changed even when the restore has to wait for a
    /// readable display inventory: that deferral stays on the lifecycle
    /// queue, is diagnosed once and is retried by the reconcile, instead of
    /// being reported as a press that did nothing.
    fn toggle_monocle_off(&mut self, space: spool_domain::SpaceId) -> EngineCommandResult {
        self.spaces.set_monocle_in_space(space, false);
        match self.exit_maximize_in_space(space) {
            MaximizeExitAttempt::Exited | MaximizeExitAttempt::NothingToExit => {
                self.maximize_exits.pending_spaces.remove(&space);
                self.maximize_exits.reported_failures.remove(&space);
            }
            MaximizeExitAttempt::Deferred(reason) => {
                self.maximize_exits.pending_spaces.insert(space);
                self.maximize_exits.reported_failures.remove(&space);
                self.report_error(
                    "maximize exit deferred on Monocle toggle-off",
                    format!("Space #{}: {reason}", space.0),
                );
            }
        }
        EngineCommandResult::Maximized {
            outcome: MaximizeOutcome::Exited,
        }
    }

    /// Re-evaluate the current Space's Monocle target. Every trigger the
    /// Amendment names (focus change, Space change, the toggle, a vanished
    /// target and a display change) funnels through this one body.
    pub(in crate::engine_host) fn evaluate_monocle_for_current_space(&mut self) {
        if let Some(space) = self.spaces.current_space() {
            self.evaluate_monocle_for_space(space);
        }
    }

    /// Re-evaluate one Space's Monocle target from the focus event trace.
    ///
    /// A Space that is not in Monocle, not visible, or whose target needs a
    /// fact this engine cannot read simply does not move; every path that had
    /// something to say reports through the window diagnostics of the step
    /// that refused.
    pub(in crate::engine_host) fn evaluate_monocle_for_space(
        &mut self,
        space: spool_domain::SpaceId,
    ) {
        if !self.spaces.is_monocle_in_space(space)
            || !self.desktop_io_enabled
            || !self.facts.effective_tiling_enabled()
            || self.floating_geometry_settling
        {
            return;
        }
        // Only a Space a display shows evaluates; another Space's Monocle
        // freezes exactly as another Space's focus does.
        if self.space_is_visible(space) != Some(true) {
            return;
        }
        match spool_domain::monocle_decision(
            true,
            self.spaces
                .maximize_for_space(space)
                .map(|state| state.target),
            self.monocle_focus_fact(space),
        ) {
            spool_domain::MonocleDecision::Maximize(target) => {
                self.monocle_maximize_target(space, target);
            }
            // Target := none. The mode stays on: the next tiling focus
            // maximizes again without another press. The focus itself caused
            // this exit, so it must not be taken back from the window the user
            // just chose.
            spool_domain::MonocleDecision::Restore => {
                self.exit_maximize_in_space_with_focus(space, false);
            }
            spool_domain::MonocleDecision::Keep | spool_domain::MonocleDecision::Off => {}
        }
    }

    /// Classify the focus event trace against the Space being evaluated.
    ///
    /// The standard-window classification decides before the layer does
    /// (2026-12-06 second Amendment): a save panel, sheet or dialog that sits
    /// in the Floating Layer must freeze the layout instead of reading as a
    /// floating target. A Window Chain member needs no AX read — the chain's
    /// entry whitelist requires the standard-window subrole — so only the
    /// other branches ask the desktop for the window's facts.
    fn monocle_focus_fact(&self, space: spool_domain::SpaceId) -> spool_domain::MonocleFocusFact {
        use spool_domain::MonocleFocusFact;
        // No readable focus window is a missing fact, not a change: freezing
        // is the only fail-closed answer (ADR-0032 constraint 3).
        let Some(focused) = self.focus_event() else {
            return MonocleFocusFact::Unknown;
        };
        if self
            .spaces
            .view(space)
            .is_some_and(|view| view.window_chain().contains(focused))
        {
            return MonocleFocusFact::Tiled(focused);
        }
        // Everything outside the chain is classified from its own live facts:
        // a non-standard window freezes the layout whatever layer it sits in.
        let Some(surface) = self.active_surface(focused) else {
            return MonocleFocusFact::Unknown;
        };
        let live = match self.desktop.live_window(surface) {
            Ok(Some(live)) => live,
            Ok(None) | Err(_) => return MonocleFocusFact::Unknown,
        };
        if spool_domain::is_non_standard_window(&live) {
            return MonocleFocusFact::NonStandard;
        }
        if let Some(other) = self.spaces.window_space(focused)
            && other != space
        {
            return MonocleFocusFact::OtherSpace;
        }
        // "Tileable" means this standard window can take the maximize write.
        // Without a readable frame there is no return frame, so it is not a
        // target and the active maximize is restored instead.
        if live.frame.is_none() || !live.is_layout_writable_ignoring_on_screen() {
            return MonocleFocusFact::Unmaximizable;
        }
        MonocleFocusFact::FloatingStandard(focused)
    }

    /// Bring `space`'s active maximize to `target`: a handoff when one window
    /// already holds the frame, an entry when it does not.
    fn monocle_maximize_target(&mut self, space: spool_domain::SpaceId, target: LogicalWindowId) {
        match self
            .spaces
            .maximize_for_space(space)
            .map(|state| state.target)
        {
            Some(previous) if previous == target => {}
            Some(previous) => self.monocle_handoff(space, previous, target),
            None => self.enter_maximize_for(space, target),
        }
    }

    /// The Maximize entry for one explicit tiling target.
    ///
    /// Every reason this could not complete is reported through the existing
    /// window diagnostics and leaves the Space without a target; the next
    /// evaluation retries instead of guessing a frame.
    fn enter_maximize_for(&mut self, space: spool_domain::SpaceId, target: LogicalWindowId) {
        let Some(target_surface) = self.active_surface(target) else {
            return;
        };
        let Some(display) = self.display_for_space(space) else {
            self.report_window_error(
                "maximize entry without display facts",
                target_surface,
                "the display inventory named no display for this Space".into(),
            );
            return;
        };
        let memory = self.spaces.layout_memory_for_space(space);
        // The return frame is the container frame the ordinary layout gives the
        // window (ADR-0023 Amendment §3). A Window Chain target reads it from
        // the tree, which keeps the entry from depending on the AX snapshot the
        // user's click just invalidated. A Floating Layer or unmanaged standard
        // target has no container: its return frame is the live floating frame
        // it had when Maximize began. The Layout Memory rect is only the
        // fallback for an unreadable live frame, because for a floating window
        // the only rect it can hold is one the engine itself wrote earlier.
        let container_frame = self.container_frame_in_space(space, target, &display);
        let live_frame = self
            .desktop
            .live_window(target_surface)
            .ok()
            .flatten()
            .and_then(|live| live.frame);
        let remembered_frame = memory.and_then(|memory| memory.interaction_rect(target));
        let Some(target_return_frame) = container_frame.or(live_frame).or(remembered_frame) else {
            self.report_window_error(
                "maximize target frame unreadable",
                target_surface,
                "the Space has no container geometry for the window".into(),
            );
            return;
        };
        let window_ids = self.spaces.window_ids_for_space(space);
        let mut parked_return_frames = std::collections::BTreeMap::new();
        for window_id in window_ids.iter().filter(|window_id| **window_id != target) {
            let live = self
                .active_surface(*window_id)
                .and_then(|surface| self.desktop.live_window(surface).ok().flatten());
            if live.as_ref().is_some_and(|live| {
                spool_domain::maximize_window_disposition(live)
                    == spool_domain::MaximizeWindowDisposition::LeaveVisible
            }) {
                continue;
            }
            let frame = memory
                .and_then(|memory| memory.interaction_rect(*window_id))
                .or_else(|| live.and_then(|live| live.frame));
            if let Some(frame) = frame {
                parked_return_frames.insert(*window_id, frame);
            }
        }
        if self
            .spaces
            .start_maximize_in_space(space, target, target_return_frame, parked_return_frames)
            .is_none()
        {
            return;
        }
        self.cancel_all_pointer_interactions();
        self.apply_maximize_layout_in_space(space, &display);
        self.sync_standin_visibility_from_current_displays();
        self.retain_managed_standins();
        self.activate_window(target_surface);
        self.raise_floating_windows();
        // The maximized window covers the Space's container geometry: retract
        // the tiled Split Handles now instead of waiting for the next reconcile,
        // which derives the same empty list from the parking pass.
        self.present_split_handles_for_space(space, &display);
        self.present_backdrop();
    }

    /// Hand the maximize frame from `previous` to `target` inside one Space,
    /// writing exactly those two windows (ADR-0023 Amendment §3).
    fn monocle_handoff(
        &mut self,
        space: spool_domain::SpaceId,
        previous: LogicalWindowId,
        target: LogicalWindowId,
    ) {
        let Some(target_surface) = self.active_surface(target) else {
            return;
        };
        let Some(display) = self.display_for_space(space) else {
            self.report_window_error(
                "monocle handoff without display facts",
                target_surface,
                "the display inventory named no display for this Space".into(),
            );
            return;
        };
        let Some(handoff) = self.monocle_handoff_facts(space, previous, target, &display) else {
            return;
        };
        // A handoff re-judges this Space's windows, so a neighbour list left
        // by an interrupted exit must not fire on the incoming target's
        // endpoint (Item #196).
        self.pending_maximize_exit_siblings
            .retain(|_, pending| pending.space != space);
        self.settle_pending_maximize_standins();
        let pass_now = std::time::Instant::now();
        let registry_writer = registry_ports::RegistryWriter::new(&self.writer, &self.identity);
        let writer = InteractiveWindowWriter(&registry_writer);
        let writer = standins::ControlGraceWriter::new(&writer, self.control_grace());
        let Some(report) = self.spaces.apply_monocle_handoff(
            &handoff,
            &writer,
            &self.desktop_diagnostics,
            self.standins.as_mut(),
        ) else {
            return;
        };
        self.finish_transient_maximize_pass(space, &report, pass_now);
        self.sync_standin_visibility_from_current_displays();
        self.retain_managed_standins();
        self.activate_window(target_surface);
        self.present_split_handles_for_space(space, &display);
        self.present_backdrop();
    }

    /// Both return frames a handoff writes, resolved from engine truth: the
    /// container geometry the ordinary layout gives the windows. A window that
    /// left the chain keeps the frame its maximize record already holds.
    fn monocle_handoff_facts(
        &mut self,
        space: spool_domain::SpaceId,
        previous: LogicalWindowId,
        target: LogicalWindowId,
        display: &DisplayInfo,
    ) -> Option<spool_domain::MonocleHandoff> {
        let target_surface = self.active_surface(target)?;
        let previous_surface = self.active_surface(previous)?;
        // The incoming target may be a Floating Layer window the current entry
        // already parked, so its ordinary frame is the recorded return frame
        // before the live read, which would name the offscreen park.
        let parked_target_frame = self
            .spaces
            .maximize_for_space(space)
            .and_then(|state| state.parked_return_frames.get(&target).copied());
        let live_target_frame = self
            .desktop
            .live_window(target_surface)
            .ok()
            .flatten()
            .and_then(|live| live.frame);
        let Some(target_return_frame) = self
            .container_frame_in_space(space, target, display)
            .or(parked_target_frame)
            .or(live_target_frame)
        else {
            self.report_window_error(
                "monocle handoff target has no return frame",
                target_surface,
                "the Space has no container geometry for the window".into(),
            );
            return None;
        };
        let previous_return_frame = self
            .container_frame_in_space(space, previous, display)
            .or_else(|| {
                self.spaces
                    .maximize_for_space(space)
                    .map(|state| state.target_return_frame)
            });
        let Some(previous_return_frame) = previous_return_frame else {
            self.report_window_error(
                "monocle handoff has no frame for the outgoing window",
                previous_surface,
                "the maximize record holds no return frame".into(),
            );
            return None;
        };
        Some(spool_domain::MonocleHandoff {
            space,
            previous_target: previous,
            previous_return_frame,
            target,
            target_return_frame,
            target_live_frame: live_target_frame,
            screen_bounds: display.visible_frame,
        })
    }

    /// The container rectangle the ordinary layout gives one window of
    /// `space`, from the Space's own tree.
    fn container_frame_in_space(
        &self,
        space: spool_domain::SpaceId,
        window_id: LogicalWindowId,
        display: &DisplayInfo,
    ) -> Option<Rect> {
        let tree = self.spaces.tree_for_space(space)?;
        let (node_id, _) = tree.find_leaf(window_id)?;
        tree.compute_layout(display.visible_frame)
            .get(&node_id)
            .copied()
    }

    /// The display whose current Space is `space`, else the active display.
    fn display_for_space(&self, space: spool_domain::SpaceId) -> Option<DisplayInfo> {
        let displays = self.desktop.displays().ok()?;
        displays
            .iter()
            .find(|display| display.current_space == Some(space))
            .or_else(|| displays.iter().find(|display| display.is_active))
            .or_else(|| displays.first())
            .cloned()
    }
}
