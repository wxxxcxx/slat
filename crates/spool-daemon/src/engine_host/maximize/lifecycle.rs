use super::layout::arm_animation_guards;
use super::*;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::engine_host) struct MaximizeExitTriggers {
    /// Spaces that held transient Maximize state when the display topology
    /// changed and still owe that lifecycle exit. Snapshotting the set at the
    /// trigger keeps the intent scoped to the state it was created for: a
    /// Maximize the user enters afterwards is never a member (ADR-0032
    /// constraint 2).
    pub(in crate::engine_host) pending_spaces: BTreeSet<SpaceId>,
    /// Spaces whose deferred exit has already been diagnosed, so retrying on
    /// every dirty tick does not repeat the same event.
    pub(in crate::engine_host) reported_failures: BTreeSet<SpaceId>,
}

/// What one lifecycle exit attempt achieved for a Space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::engine_host) enum MaximizeExitAttempt {
    /// Maximize ended and its parked neighbours were restored.
    Exited,
    /// The Space no longer holds transient Maximize state; nothing to retry.
    NothingToExit,
    /// Live display facts were unreadable, so no exit plan could be built. The
    /// Space still owes an exit (ADR-0032 constraint 3).
    Deferred(String),
}

impl MaximizeExitAttempt {
    pub(in crate::engine_host) fn exited(&self) -> bool {
        matches!(self, Self::Exited)
    }
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn execute_maximize(&mut self) -> EngineCommandResult {
        if self.floating_geometry_settling || !self.desktop_io_enabled {
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            };
        }
        // The press acts on the window the user is focused on. Maximize is a
        // per-Space transient fact, so deciding from `is_maximizing()` alone
        // would exit the recorded target after focus moved to another window,
        // and the user would need a second press to maximize the new one.
        let Some(target) = self.system_focused_managed_window() else {
            // No managed focus: an active Maximize is still an explicit cancel.
            if self.spaces.is_maximizing() {
                return self.exit_maximize();
            }
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::NoFocusedWindow,
            };
        };
        let mut resumed_return_frame = None;
        if self.spaces.is_maximizing() {
            if self.spaces.maximize_target() == Some(target) {
                return self.exit_maximize();
            }
            // A sheet, dialog, or panel that briefly owns system focus is not
            // a new Maximize target; the press stays a cancel. This also keeps
            // an unreadable AX snapshot from silently replacing the visible
            // Maximize with a target we cannot park or restore.
            let can_take_over = match self.desktop.live_window(target) {
                Ok(Some(live)) => {
                    spool_domain::maximize_window_disposition(&live)
                        == spool_domain::MaximizeWindowDisposition::Park
                }
                Ok(None) | Err(_) => false,
            };
            if !can_take_over {
                return self.exit_maximize();
            }
            let Some(space) = self.spaces.current_space() else {
                return EngineCommandResult::Maximized {
                    outcome: MaximizeOutcome::Unsupported,
                };
            };
            // The old Maximize parked this window, so its live frame is
            // offscreen. The park record is the frame it must return to once
            // the new Maximize ends.
            resumed_return_frame = self
                .spaces
                .maximize_for_space(space)
                .and_then(|state| state.parked_return_frames.get(&target).copied());
            if !self.exit_maximize_in_space(space).exited() {
                return EngineCommandResult::Maximized {
                    outcome: MaximizeOutcome::Unsupported,
                };
            }
        }
        let Some(display) = self.target_display() else {
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            };
        };
        let Some(space) = self
            .spaces
            .window_space(target)
            .filter(|space| Some(*space) == self.spaces.current_space())
        else {
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            };
        };
        let memory = self.spaces.layout_memory_for_space(space);
        let target_was_proxy = memory.is_some_and(|memory| memory.has_standin_proxy(target));
        // The previous command's writes invalidate the AX snapshot, so a press
        // that lands before the next generation publishes may not read the
        // target. Layout Memory still holds the presentation that command
        // landed; use it instead of dropping the press.
        let live = match self.desktop.live_window(target) {
            Ok(Some(live)) => Some(live),
            Ok(None) => {
                return EngineCommandResult::Maximized {
                    outcome: MaximizeOutcome::NoFocusedWindow,
                };
            }
            Err(error) => {
                self.report_window_error("maximize target unreadable", target, error.to_string());
                None
            }
        };
        let remembered_frame = memory.and_then(|memory| memory.interaction_rect(target));
        let target_return_frame = resumed_return_frame.or_else(|| {
            if target_was_proxy {
                remembered_frame.or_else(|| live.as_ref().and_then(|live| live.frame))
            } else {
                live.as_ref()
                    .and_then(|live| live.frame)
                    .or(remembered_frame)
            }
        });
        let Some(target_return_frame) = target_return_frame else {
            self.report_window_error(
                "maximize target frame unreadable",
                target,
                "Accessibility returned no frame".into(),
            );
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            };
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
        if self
            .spaces
            .start_maximize(target, target_return_frame, parked_return_frames)
            .is_none()
        {
            return EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            };
        }
        self.cancel_all_pointer_interactions();
        self.apply_maximize_layout_for(&display);
        self.sync_standin_visibility_from_current_displays();
        self.retain_managed_standins();
        self.activate_window(target);
        self.raise_floating_windows();
        // The maximized window covers the Space's container geometry: retract
        // the tiled Split Handles now instead of waiting for the next
        // reconcile, which derives the same empty list from the parking pass.
        self.present_split_handles_for_space(space, &display);
        self.present_backdrop();
        EngineCommandResult::Maximized {
            outcome: MaximizeOutcome::Entered,
        }
    }

    pub(in crate::engine_host) fn apply_maximize_layout_for(&mut self, display: &DisplayInfo) {
        self.settle_pending_maximize_standins();
        let frame_writer = writers::FrameAnimatingWriter::new(&self.writer);
        let writer = InteractiveWindowWriter(&frame_writer);
        let writer = standins::ControlGraceWriter::new(&writer, self.control_grace());
        let pass_now = std::time::Instant::now();
        let report = self.spaces.apply_maximize_layout(
            display.visible_frame,
            &self.desktop,
            &writer,
            &self.desktop_diagnostics,
            self.standins.as_mut(),
        );
        let writes = report
            .window_results
            .iter()
            .filter(|result| matches!(result.status, LayoutWindowStatus::Written(_)))
            .map(|result| (result.window_id, result.transition))
            .collect::<Vec<_>>();
        self.echo_ledger.arm_pass_writes(pass_now, &writes);
        // An animated Maximize write makes the application tween the frame
        // exactly as a settled direct write does, so it arms the same bounded
        // compositor-check exemption (ADR-0044 §4). The pass is deliberately
        // outside the settled pipeline — Maximize never waits for a layout
        // reconcile — so it arms its own exemption from its own clock.
        if let Some(memory) = self.spaces.layout_memory_mut_for_space(None) {
            arm_animation_guards(&report, memory, pass_now);
        }
        // Item #145 ticket 2: an animated both-axes Maximize write sends its
        // position leg in this pass and owes the size leg to the engine loop.
        let space_id = self.spaces.current_space();
        self.register_frame_animations(&report, space_id, false, &BTreeSet::new(), pass_now);
        // The target's cover is retained for one frame so its real window can
        // accept the new geometry without exposing the desktop. The engine
        // loop owns that settlement (see `settle_pending_maximize_standins`);
        // waiting for the next Maximize layout pass would keep the cover up for
        // as long as the AX snapshot stays unreadable.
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
    }

    /// Settle every Maximize cover the last layout pass deliberately kept for
    /// one frame, from the facts that decide whether the real window is now
    /// what the user sees.
    ///
    /// Called from the engine loop before the reconcile gate, so a stand-in
    /// never outlives the frame that revealed its real window just because the
    /// AX snapshot is invalidated. A cover whose target cannot show the real
    /// window (another Space, minimized, off screen, unreadable) stays up and
    /// is retried on the next tick with the pass's newest write outcome.
    pub(in crate::engine_host) fn settle_pending_maximize_standins(&mut self) {
        let pending = std::mem::take(&mut self.pending_maximize_standin_settle);
        for (window_id, write) in pending {
            if EngineStandIns::settle(self.standins.as_mut(), window_id, write)
                == StandInLanding::KeepShown
            {
                self.pending_maximize_standin_settle
                    .insert(window_id, write);
            }
        }
    }

    /// Resolve a Maximize exit into one presentation per window from engine
    /// truth alone: the Window Chain geometry plus the constraints Layout
    /// Memory already recorded. No live Accessibility fact is read, so the
    /// exit cannot block on the generation its own writes just invalidated.
    ///
    /// A frame the window's known min/max constraints cannot satisfy is
    /// resolved to its `SnapshotProxy` presentation up front. That parks the
    /// real window behind a cover before it is ever written to the target
    /// frame, instead of placing it and moving it offscreen on the next pass.
    pub(in crate::engine_host) fn maximize_exit_placements(
        &self,
        space: spool_domain::SpaceId,
        exit: &spool_domain::MaximizeExit,
        display: &DisplayInfo,
    ) -> Vec<spool_domain::MaximizeExitPlacement> {
        let memory = self.spaces.layout_memory_for_space(space);
        let tree = self.spaces.view(space).map(|view| view.spine_tree());
        let layouts = tree
            .as_ref()
            .map(|tree| tree.compute_layout(display.visible_frame));
        let config = tree
            .as_ref()
            .map(|tree| tree.config.clone())
            .unwrap_or_default();

        // Evaluate a tiled window against its slot with the constraints known
        // before Maximize began. Unknown constraints stay unconstrained: exit
        // must not invent a proxy from a frame it has not read.
        let tiled_state = |window_id: WindowId| -> Option<spool_domain::WindowTileState> {
            let tree = tree.as_ref()?;
            let layouts = layouts.as_ref()?;
            let (node_id, _) = tree.find_leaf(window_id)?;
            let container = layouts.get(&node_id).copied()?;
            let limits = memory
                .and_then(|memory| memory.known_limits(window_id))
                .unwrap_or_else(spool_domain::WindowLimits::unconstrained);
            Some(spool_domain::evaluate_window_state_with_frame(
                limits,
                None,
                container,
                display.visible_frame,
                &config,
            ))
        };
        let resolve_tiled =
            |window_id: WindowId, recorded: Option<WindowTileState>, fallback: Rect| {
                // Known constraints decide the presentation outright. Only an
                // unknown constraint set falls back to the recorded proxy: it
                // must not expose a window that was parked because it did not
                // fit, when the exit cannot prove that it now does.
                let constraints_known = memory
                    .and_then(|memory| memory.known_limits(window_id))
                    .is_some_and(|limits| {
                        limits.min_width_known
                            && limits.min_height_known
                            && limits.max_width_known
                            && limits.max_height_known
                    });
                let recorded_proxy =
                    recorded.filter(|state| matches!(state, WindowTileState::SnapshotProxy { .. }));
                match tiled_state(window_id) {
                    Some(state) if constraints_known => state,
                    Some(state) => recorded_proxy.unwrap_or(state),
                    None => recorded_proxy.unwrap_or(WindowTileState::Normal { frame: fallback }),
                }
            };

        let target_state = match exit.layer {
            MaximizeLayer::Tiling => resolve_tiled(
                exit.target,
                exit.target_return_state.clone(),
                exit.target_return_frame,
            ),
            MaximizeLayer::Floating => {
                exit.target_return_state
                    .clone()
                    .unwrap_or(WindowTileState::Normal {
                        frame: exit.target_return_frame,
                    })
            }
        };

        let mut placements = vec![spool_domain::MaximizeExitPlacement {
            window_id: exit.target,
            state: target_state,
        }];
        for (window_id, frame) in &exit.parked_return_frames {
            if *window_id == exit.target {
                continue;
            }
            // A sheet/dialog/panel that was never parked keeps the frame the
            // user put it in. But a window that really carries an offscreen
            // park effect must come back even if its AX subrole has changed
            // since, otherwise exit would leave it hidden offscreen.
            if self.window_reads_as_passed_through(*window_id)
                && !self.spaces.parks_real_window(*window_id)
            {
                continue;
            }
            let recorded = exit.parked_return_states.get(window_id).cloned();
            let state = if self.spaces.is_floating_container(*window_id) {
                recorded.unwrap_or(WindowTileState::Normal { frame: *frame })
            } else {
                resolve_tiled(*window_id, recorded, *frame)
            };
            placements.push(spool_domain::MaximizeExitPlacement {
                window_id: *window_id,
                state,
            });
        }
        placements
    }

    fn window_reads_as_passed_through(&self, window_id: WindowId) -> bool {
        self.desktop
            .live_window(window_id)
            .ok()
            .flatten()
            .is_some_and(|live| {
                spool_domain::maximize_window_disposition(&live)
                    == spool_domain::MaximizeWindowDisposition::LeaveVisible
            })
    }
}
