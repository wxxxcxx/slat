//! Per-window Maximize entry, exit and focus response
//! (ADR-0023 2026-12-19 Amendment).
//!
//! Alt+Enter binds Maximize to the one window focused when it is pressed. The
//! target may be tiled or a standard floating window; every other managed
//! window of the Space is parked without a stand-in. Pressing again, closing
//! the target, focusing a parked managed window, or a new window joining the
//! Space ends Maximize and restores the ordinary Window Chain layout.

use super::lifecycle::MaximizeExitAttempt;
use super::*;
use slat_platform_api::legacy::LayoutMemoryExt;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Tiling-off retires Maximize everywhere: every Space's active maximize
    /// exits before the tree stops being laid out.
    pub(in crate::engine_host) fn close_maximize_modes(&mut self) {
        for (space, attempt) in self.exit_maximize_in_all_spaces() {
            match attempt {
                MaximizeExitAttempt::Exited | MaximizeExitAttempt::NothingToExit => {}
                MaximizeExitAttempt::Deferred(reason) => self.report_error(
                    "maximize exit deferred on tiling-off",
                    format!("Space #{}: {reason}", space.0),
                ),
            }
        }
        self.maximize_exits.pending_spaces.clear();
        self.maximize_exits.reported_failures.clear();
    }

    /// The Maximize hotkey. When the current Space is already maximizing this
    /// exits and restores the parked windows; otherwise it maximizes the live
    /// focused window of the current Space.
    pub(crate) fn execute_maximize(&mut self) -> EngineCommandResult {
        if self.is_floating_geometry_settling()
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
        if self.space_is_maximizing(space) {
            return self.exit_maximize_on_press(space);
        }
        let focused = match self.live_focused_window_id() {
            Ok(Some(window_id)) => window_id,
            Ok(None) => {
                return EngineCommandResult::Maximized {
                    outcome: MaximizeOutcome::NoFocusedWindow,
                };
            }
            Err(_) => {
                return EngineCommandResult::Maximized {
                    outcome: MaximizeOutcome::Unsupported,
                };
            }
        };
        let Some(target) = self.logical_for_surface(focused) else {
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            };
        };
        if !self.spaces.contains_window_in_space(space, target) {
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            };
        }
        let Some(target_surface) = self.active_surface(target) else {
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            };
        };
        let live = match self.desktop.live_window(target_surface) {
            Ok(Some(live)) => live,
            _ => {
                return EngineCommandResult::Maximized {
                    outcome: MaximizeOutcome::Unsupported,
                };
            }
        };
        if slat_platform_api::legacy::is_non_standard_window(&live)
            || !live.is_layout_writable_ignoring_on_screen()
        {
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            };
        }
        let outcome = if self.enter_maximize_for(space, target) {
            MaximizeOutcome::Entered
        } else {
            MaximizeOutcome::Unsupported
        };
        EngineCommandResult::Maximized { outcome }
    }

    /// End the active maximize on a second Alt+Enter press. A deferred restore
    /// stays on the lifecycle queue and retries on reconcile.
    fn exit_maximize_on_press(
        &mut self,
        space: slat_platform_api::legacy::SpaceId,
    ) -> EngineCommandResult {
        match self.exit_maximize_in_space(space) {
            MaximizeExitAttempt::Exited | MaximizeExitAttempt::NothingToExit => {
                self.maximize_exits.pending_spaces.remove(&space);
                self.maximize_exits.reported_failures.remove(&space);
            }
            MaximizeExitAttempt::Deferred(reason) => {
                self.maximize_exits.pending_spaces.insert(space);
                self.maximize_exits.reported_failures.remove(&space);
                self.report_error(
                    "maximize exit deferred on Maximize press",
                    format!("Space #{}: {reason}", space.0),
                );
            }
        }
        EngineCommandResult::Maximized {
            outcome: MaximizeOutcome::Exited,
        }
    }

    /// Re-evaluate the current Space's Maximize focus response. Focus changes,
    /// Space changes and reconcile passes funnel through this one body.
    pub(in crate::engine_host) fn evaluate_maximize_for_current_space(&mut self) {
        if let Some(space) = self.spaces.current_space() {
            self.evaluate_maximize_for_space(space);
        }
    }

    /// End Maximize when the focus moved to a different managed window of the
    /// visible Space; every other focus fact keeps the layout frozen.
    pub(in crate::engine_host) fn evaluate_maximize_for_space(
        &mut self,
        space: slat_platform_api::legacy::SpaceId,
    ) {
        if !self.desktop_io_enabled
            || !self.facts.effective_tiling_enabled()
            || self.is_floating_geometry_settling()
        {
            return;
        }
        if self.space_is_visible(space) != Some(true) {
            return;
        }
        match slat_platform_api::legacy::monocle_decision(
            self.spaces
                .maximize_for_space(space)
                .map(|state| state.target),
            self.maximize_focus_fact(space),
        ) {
            slat_platform_api::legacy::MonocleDecision::Restore => {
                // The focus itself caused this exit, so do not take focus back
                // from the window the user just chose.
                self.exit_maximize_in_space_with_focus(space, false);
            }
            slat_platform_api::legacy::MonocleDecision::Keep => {}
        }
    }

    /// Exit Maximize in any Space whose target vanished or whose Window Chain
    /// gained a new window. Runs after a reconcile pass, before focus response.
    pub(in crate::engine_host) fn exit_maximize_for_changed_windows(&mut self) {
        for space in self.spaces.maximizing_spaces() {
            let Some(state) = self.spaces.maximize_for_space(space) else {
                continue;
            };
            let target_lost = !self.spaces.contains_window_in_space(space, state.target);
            let new_chain_window = self
                .spaces
                .view(space)
                .map(|view| view.window_chain().window_ids())
                .unwrap_or_default()
                .into_iter()
                .any(|window_id| {
                    if state.chain_at_entry.contains(&window_id) {
                        return false;
                    }
                    // Sheets, open/save panels and dialogs may enter the
                    // recorded list but stay visible; only a parkable standard
                    // window joining the Space ends Maximize.
                    self.active_surface(window_id)
                        .and_then(|surface| self.desktop.live_window(surface).ok().flatten())
                        .is_some_and(|live| {
                            slat_platform_api::legacy::maximize_window_disposition(&live)
                                == slat_core::MaximizeWindowDisposition::Park
                        })
                });
            if !target_lost && !new_chain_window {
                continue;
            }
            match self.exit_maximize_in_space(space) {
                MaximizeExitAttempt::Exited | MaximizeExitAttempt::NothingToExit => {}
                MaximizeExitAttempt::Deferred(reason) => {
                    self.maximize_exits.pending_spaces.insert(space);
                    self.maximize_exits.reported_failures.remove(&space);
                    self.report_error(
                        "maximize exit deferred on window change",
                        format!("Space #{}: {reason}", space.0),
                    );
                }
            }
        }
    }

    /// Classify the focus event trace against the Space being evaluated.
    fn maximize_focus_fact(
        &self,
        space: slat_platform_api::legacy::SpaceId,
    ) -> slat_platform_api::legacy::MonocleFocusFact {
        use slat_platform_api::legacy::MonocleFocusFact;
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
        let Some(surface) = self.active_surface(focused) else {
            return MonocleFocusFact::Unknown;
        };
        let live = match self.desktop.live_window(surface) {
            Ok(Some(live)) => live,
            Ok(None) | Err(_) => return MonocleFocusFact::Unknown,
        };
        if slat_platform_api::legacy::is_non_standard_window(&live) {
            return MonocleFocusFact::NonStandard;
        }
        match self.spaces.window_space(focused) {
            Some(other) if other != space => return MonocleFocusFact::OtherSpace,
            None => return MonocleFocusFact::Unmanaged,
            Some(_) => {}
        }
        if live.frame.is_none() || !live.is_layout_writable_ignoring_on_screen() {
            return MonocleFocusFact::Unmaximizable;
        }
        MonocleFocusFact::FloatingStandard(focused)
    }

    /// Maximize one explicit target of `space`. Returns whether the transient
    /// record was started. Every failure reports through window diagnostics
    /// and leaves the Space without a target.
    fn enter_maximize_for(
        &mut self,
        space: slat_platform_api::legacy::SpaceId,
        target: LogicalWindowId,
    ) -> bool {
        let Some(target_surface) = self.active_surface(target) else {
            return false;
        };
        let Some(display) = self.display_for_space(space) else {
            self.report_window_error(
                "maximize entry without display facts",
                target_surface,
                "the display inventory named no display for this Space".into(),
            );
            return false;
        };
        let memory = self.spaces.layout_memory_for_space(space);
        // A tiled target returns to its chain container; a floating target
        // returns to its live floating frame (or the remembered rect when the
        // live read is unavailable, as for a parked proxy).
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
            return false;
        };
        let window_ids = self.spaces.window_ids_for_space(space);
        let mut parked_return_frames = std::collections::BTreeMap::new();
        for window_id in window_ids.iter().filter(|window_id| **window_id != target) {
            // Tiled windows already have cached interaction rects and are
            // never LeaveVisible sheets/dialogs; only floating windows need a
            // live disposition check here.
            if !self.spaces.is_floating_container(*window_id)
                && let Some(frame) = memory.and_then(|memory| memory.interaction_rect(*window_id))
            {
                parked_return_frames.insert(*window_id, frame);
                continue;
            }
            let live = self
                .active_surface(*window_id)
                .and_then(|surface| self.desktop.live_window(surface).ok().flatten());
            if live.as_ref().is_some_and(|live| {
                slat_platform_api::legacy::maximize_window_disposition(live)
                    == slat_core::MaximizeWindowDisposition::LeaveVisible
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
            return false;
        }
        self.cancel_all_pointer_interactions();
        // Cancel any in-flight layout/exit animations in this Space so an
        // interrupted exit's sibling pull-back cannot land over the newly
        // entered Maximize.
        self.cancel_frame_animations("maximize entry re-judges every window");
        for window_id in &window_ids {
            self.presentation.abandon(*window_id);
        }
        let report = self.apply_maximize_layout_deferred(space, &display);
        self.sync_standin_visibility_from_current_displays();
        self.retain_managed_standins();
        self.activate_window(target_surface);
        self.raise_floating_windows();
        // The maximized window covers the Space's container geometry: retract
        // the tiled Split Handles now instead of waiting for the next reconcile.
        self.present_split_handles_for_space(space, &display);
        self.present_backdrop();
        // Launch AppKit stand-in flights last so no CGS/AX/backdrop work eats
        // into the animation's first frames.
        self.launch_maximize_cover_flights(&report, std::time::Instant::now());
        true
    }

    /// The no-op result for a tiling layout command pressed during Maximize.
    pub(in crate::engine_host) fn maximized_layout_noop(
        &self,
        command: &EngineCommand,
    ) -> Option<EngineCommandResult> {
        Some(match command {
            EngineCommand::Focus { command, .. } => EngineCommandResult::Focused {
                command: *command,
                owner: FocusOwner::None,
                focused_window: None,
                changed: false,
            },
            EngineCommand::Swap(_) | EngineCommand::SwapContainers { .. } => {
                EngineCommandResult::Swapped {
                    outcome: ContainerSwapOutcome::Rejected(ContainerSwapRejection::Busy),
                }
            }
            EngineCommand::Insert { .. } | EngineCommand::InsertFocused(_) => {
                EngineCommandResult::Inserted {
                    outcome: Err(slat_platform_api::legacy::WindowInsertError::Busy),
                }
            }
            EngineCommand::SetSlotProfileRatio { .. }
            | EngineCommand::AdjustLayoutRatio(_)
            | EngineCommand::ResetSlotProfile
            | EngineCommand::UndoSlotProfileReset => EngineCommandResult::SlotProfileEdited {
                outcome: slat_platform_api::legacy::SlotProfileEditOutcome::Busy,
            },
            _ => return None,
        })
    }

    /// The container rectangle the ordinary layout gives one window of
    /// `space`, from the Space's own tree.
    fn container_frame_in_space(
        &self,
        space: slat_platform_api::legacy::SpaceId,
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
    fn display_for_space(&self, space: slat_platform_api::legacy::SpaceId) -> Option<DisplayInfo> {
        let displays = self.desktop.displays().ok()?;
        displays
            .iter()
            .find(|display| display.current_space == Some(space))
            .or_else(|| displays.iter().find(|display| display.is_active))
            .or_else(|| displays.first())
            .cloned()
    }
}
