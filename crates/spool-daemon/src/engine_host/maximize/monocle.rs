//! Monocle: the per-Known-Space display mode the Maximize hotkey toggles
//! (ADR-0023 2026-12-06 Amendment).
//!
//! The mode keeps the Space's transient Maximize record alive while the focus
//! moves: the target follows the focus event trace, a handoff rewrites only the
//! outgoing and incoming windows, and a displaced focus restores the ordinary
//! layout without ending the mode. Only the visible Space evaluates, and only
//! tiling windows can ever be targets.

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
            self.spaces.set_monocle_in_space(space, false);
            self.maximize_exits.pending_spaces.remove(&space);
            self.maximize_exits.reported_failures.remove(&space);
            // Turning the mode off ends the active maximize outright: every
            // parked neighbour comes back and the target returns to its slot.
            return if self.exit_maximize_in_space(space).exited() {
                EngineCommandResult::Maximized {
                    outcome: MaximizeOutcome::Exited,
                }
            } else {
                EngineCommandResult::Maximized {
                    outcome: MaximizeOutcome::Unsupported,
                }
            };
        }
        self.spaces.set_monocle_in_space(space, true);
        // The flag alone moves nothing: the target rule decides the first
        // target from the same focus trace every later change uses.
        let _ = self.evaluate_monocle_for_space(space);
        EngineCommandResult::Maximized {
            outcome: MaximizeOutcome::Entered,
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
    /// Returns whether the layout was written.
    pub(in crate::engine_host) fn evaluate_monocle_for_space(
        &mut self,
        space: spool_domain::SpaceId,
    ) -> bool {
        if !self.spaces.is_monocle_in_space(space)
            || !self.desktop_io_enabled
            || !self.facts.effective_tiling_enabled()
            || self.floating_geometry_settling
        {
            return false;
        }
        // Only a Space a display shows evaluates; another Space's Monocle
        // freezes exactly as another Space's focus does.
        if self.space_is_visible(space) != Some(true) {
            return false;
        }
        let decision = spool_domain::monocle_decision(
            true,
            self.spaces
                .maximize_for_space(space)
                .map(|state| state.target),
            self.monocle_focus_fact(space),
        );
        match decision {
            spool_domain::MonocleDecision::Maximize(target) => {
                self.monocle_maximize_target(space, target)
            }
            // Target := none. The mode stays on: the next tiling focus
            // maximizes again without another press.
            spool_domain::MonocleDecision::Restore => self.exit_maximize_in_space(space).exited(),
            spool_domain::MonocleDecision::Keep | spool_domain::MonocleDecision::Off => false,
        }
    }

    /// Classify the focus event trace against the Space being evaluated.
    fn monocle_focus_fact(&self, space: spool_domain::SpaceId) -> spool_domain::MonocleFocusFact {
        use spool_domain::MonocleFocusFact;
        let Some(focused) = self.focus_event() else {
            // No focus event names anything: that is a displaced focus, not a
            // missing evaluation.
            return MonocleFocusFact::Displaced;
        };
        if self
            .spaces
            .view(space)
            .is_some_and(|view| view.window_chain().contains(focused))
        {
            return MonocleFocusFact::Tiled(focused);
        }
        if self
            .spaces
            .view(space)
            .is_some_and(|view| view.floating_layer().contains(focused))
        {
            return MonocleFocusFact::Displaced;
        }
        if let Some(other) = self.spaces.window_space(focused)
            && other != space
        {
            return MonocleFocusFact::OtherSpace;
        }
        // An unmanaged window still splits into the standard/unmanaged case
        // (target cleared) and the sheet/dialog/menu case (layout frozen).
        // The standard-window classification is the existing Maximize
        // disposition; an unreadable read freezes rather than guesses.
        match self.desktop.live_window(focused) {
            Ok(Some(live)) => match spool_domain::maximize_window_disposition(&live) {
                spool_domain::MaximizeWindowDisposition::Park => MonocleFocusFact::Displaced,
                spool_domain::MaximizeWindowDisposition::LeaveVisible => {
                    MonocleFocusFact::NonStandard
                }
            },
            Ok(None) | Err(_) => MonocleFocusFact::Unknown,
        }
    }

    /// Bring `space`'s active maximize to `target`: a handoff when one window
    /// already holds the frame, an entry when it does not.
    fn monocle_maximize_target(&mut self, space: spool_domain::SpaceId, target: WindowId) -> bool {
        match self
            .spaces
            .maximize_for_space(space)
            .map(|state| state.target)
        {
            Some(previous) if previous == target => false,
            Some(previous) => self.monocle_handoff(space, previous, target),
            None => self.enter_maximize_for(space, target),
        }
    }

    /// The Maximize entry for one explicit tiling target.
    ///
    /// Every reason this could not complete is reported through the existing
    /// unreadable-window diagnostics and leaves the Space without a target; the
    /// next evaluation retries instead of guessing a frame.
    fn enter_maximize_for(&mut self, space: spool_domain::SpaceId, target: WindowId) -> bool {
        let Some(display) = self.display_for_space(space) else {
            return false;
        };
        if !self.spaces.is_tiling_window_in_space(space, target) {
            return false;
        }
        let memory = self.spaces.layout_memory_for_space(space);
        let target_was_proxy = memory.is_some_and(|memory| memory.has_standin_proxy(target));
        // The return frame is the container frame the ordinary layout gives the
        // window (ADR-0023 Amendment §3). Reading it from the tree keeps the
        // entry from depending on the AX snapshot the user's click just
        // invalidated; a Space without a tree falls back to the remembered
        // interaction rect, exactly as the old press did.
        let container_frame = self
            .spaces
            .view(space)
            .map(|view| view.spine_tree().compute_layout(display.visible_frame))
            .and_then(|layouts| {
                let tree = self.spaces.tree_for_space(space)?;
                let (node_id, _) = tree.find_leaf(target)?;
                layouts.get(&node_id).copied()
            });
        let remembered_frame = memory.and_then(|memory| memory.interaction_rect(target));
        let target_return_frame = container_frame.or(remembered_frame);
        let Some(target_return_frame) = target_return_frame else {
            self.report_window_error(
                "maximize target frame unreadable",
                target,
                "the Space has no container geometry for the window".into(),
            );
            return false;
        };
        let window_ids = self.spaces.window_ids_for_space(space);
        let mut parked_return_frames = std::collections::BTreeMap::new();
        for window_id in window_ids.iter().filter(|window_id| **window_id != target) {
            let live = self.desktop.live_window(*window_id).ok().flatten();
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
        let _ = target_was_proxy;
        if self
            .spaces
            .start_maximize_in_space(space, target, target_return_frame, parked_return_frames)
            .is_none()
        {
            return false;
        }
        self.cancel_all_pointer_interactions();
        self.apply_maximize_layout_in_space(space, &display);
        self.sync_standin_visibility_from_current_displays();
        self.retain_managed_standins();
        self.activate_window(target);
        self.raise_floating_windows();
        // The maximized window covers the Space's container geometry: retract
        // the tiled Split Handles now instead of waiting for the next reconcile,
        // which derives the same empty list from the parking pass.
        self.present_split_handles_for_space(space, &display);
        self.present_backdrop();
        true
    }

    /// Hand the maximize frame from `previous` to `target` inside one Space,
    /// writing exactly those two windows (ADR-0023 Amendment §3).
    fn monocle_handoff(
        &mut self,
        space: spool_domain::SpaceId,
        previous: WindowId,
        target: WindowId,
    ) -> bool {
        let Some(display) = self.display_for_space(space) else {
            return false;
        };
        // Both return frames come from engine truth: the container geometry the
        // ordinary layout would give the window. A window that left the chain
        // keeps the frame its maximize record already holds.
        let layouts = self
            .spaces
            .view(space)
            .map(|view| view.spine_tree().compute_layout(display.visible_frame));
        let container_frame = |window_id: WindowId| {
            let tree = self.spaces.tree_for_space(space)?;
            let (node_id, _) = tree.find_leaf(window_id)?;
            layouts.as_ref()?.get(&node_id).copied()
        };
        let Some(target_return_frame) = container_frame(target) else {
            return false;
        };
        let previous_return_frame = container_frame(previous).or_else(|| {
            self.spaces
                .maximize_for_space(space)
                .map(|state| state.target_return_frame)
        });
        let Some(previous_return_frame) = previous_return_frame else {
            return false;
        };
        let handoff = spool_domain::MonocleHandoff {
            space,
            previous_target: previous,
            previous_return_frame,
            target,
            target_return_frame,
            screen_bounds: display.visible_frame,
        };
        let pass_now = std::time::Instant::now();
        let grace = standins::ControlGraceWriter::new(&self.writer, self.control_grace());
        let Some(report) = self.spaces.apply_monocle_handoff(
            &handoff,
            &grace,
            &self.desktop_diagnostics,
            self.standins.as_mut(),
        ) else {
            return false;
        };
        let writes = report
            .window_results
            .iter()
            .filter(|result| matches!(result.status, LayoutWindowStatus::Written(_)))
            .map(|result| (result.window_id, result.transition))
            .collect::<Vec<_>>();
        self.echo_ledger.arm_pass_writes(pass_now, &writes);
        self.settle_pending_maximize_standins();
        for window_id in &report.standin_dismissals {
            let write = report
                .window_results
                .iter()
                .find(|result| result.window_id == *window_id)
                .map_or(StandInWrite::Rejected, |result| {
                    StandInWrite::from_layout_status(&result.status)
                });
            self.pending_maximize_standin_settle
                .insert(*window_id, write);
        }
        self.defer_layout_if_unreadable(&report);
        self.sync_standin_visibility_from_current_displays();
        self.retain_managed_standins();
        self.activate_window(target);
        self.present_split_handles_for_space(space, &display);
        self.present_backdrop();
        true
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
