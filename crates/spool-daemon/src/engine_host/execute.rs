use super::*;

/// Who asked for a Window Activation. Neither path may move the user's Space:
/// directional commands treat an invisible target as "no window found", and a
/// click operates only on what is already visible. Only commands that name an
/// explicit target go through the Space-switching path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ActivationSpaceOrigin {
    Command,
    Pointer,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum DirectionalHotkeyOutcome {
    FloatingMove(FloatingMoveOutcome),
    Swapped(ContainerSwapOutcome),
    Paused(PauseReason),
    UnexpectedResult,
    NoFocus,
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn execute(&mut self, command: EngineCommand) -> EngineCommandResult {
        self.layout_deferred = false;
        if matches!(command, EngineCommand::Maximize) {
            return self.execute_maximize();
        }
        if matches!(command, EngineCommand::Toggle) && self.facts.tiling_enabled() {
            self.exit_maximize_in_all_spaces();
        }
        if self.floating_geometry_settling {
            return match command {
                EngineCommand::Maximize => EngineCommandResult::Maximized {
                    outcome: MaximizeOutcome::Unsupported,
                },
                EngineCommand::Toggle => EngineCommandResult::Toggled {
                    tiling_enabled: self.facts.tiling_enabled(),
                },
                EngineCommand::ToggleFloating => {
                    EngineCommandResult::ToggledFloating { layer: None }
                }
                EngineCommand::Focus { command, .. } => EngineCommandResult::Focused {
                    command,
                    owner: self.spaces.focus_owner(),
                    focused_window: self.spaces.focused_window_id(),
                    changed: false,
                },
                EngineCommand::Swap(_) | EngineCommand::SwapContainers { .. } => {
                    EngineCommandResult::Swapped {
                        outcome: ContainerSwapOutcome::Rejected(ContainerSwapRejection::Busy),
                    }
                }
                EngineCommand::Insert { .. } | EngineCommand::InsertFocused(_) => {
                    EngineCommandResult::Inserted {
                        outcome: Err(spool_domain::WindowInsertError::Busy),
                    }
                }
                EngineCommand::SetSlotProfileRatio { .. }
                | EngineCommand::AdjustLayoutRatio(_)
                | EngineCommand::ResetSlotProfile
                | EngineCommand::UndoSlotProfileReset => EngineCommandResult::SlotProfileEdited {
                    outcome: spool_domain::SlotProfileEditOutcome::Busy,
                },
            };
        }
        let toggle_parked_restore =
            if matches!(command, EngineCommand::Toggle) && self.facts.tiling_enabled() {
                self.spaces
                    .parked_window_ids()
                    .into_iter()
                    .map(|window_id| {
                        let rect = self
                            .spaces
                            .window_space(window_id)
                            .and_then(|space| self.spaces.layout_memory_for_space(space))
                            .and_then(|memory| memory.interaction_rect(window_id));
                        (window_id, rect)
                    })
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
        let toggle_floating_restore = if matches!(command, EngineCommand::ToggleFloating) {
            self.spaces.current_view().and_then(|view| {
                if view.focus_owner().floating_window_id().is_some() {
                    return None;
                }
                let window_id = view
                    .focus_owner()
                    .tiling_window_id()
                    .or_else(|| view.window_chain().window_ids().first().copied())?;
                view.layout_memory()
                    .parks_real_window(window_id)
                    .then(|| (window_id, view.layout_memory().interaction_rect(window_id)))
            })
        } else {
            None
        };
        let ratio_shortcut = match command {
            EngineCommand::AdjustLayoutRatio(action) => Some(action),
            _ => None,
        };
        let result = if matches!(command, EngineCommand::ToggleFloating) {
            match self.toggle_rule_ignored_window() {
                Some(layer) => EngineCommandResult::ToggledFloating { layer: Some(layer) },
                None => self.facts.execute(&mut self.spaces, command),
            }
        } else {
            self.facts.execute(&mut self.spaces, command)
        };
        if self
            .slot_drag
            .as_ref()
            .is_some_and(|drag| !self.slot_drag_is_current(drag))
        {
            self.cancel_slot_drag();
        }
        match result {
            EngineCommandResult::Maximized { .. } => {}
            EngineCommandResult::Toggled {
                tiling_enabled: true,
            } => self.retile_and_apply(),
            EngineCommandResult::Toggled {
                tiling_enabled: false,
            } => {
                if self.desktop_io_enabled {
                    let fallback = self.target_display().map(|display| display.visible_frame);
                    for (window_id, restore_rect) in toggle_parked_restore {
                        if let Some(rect) = restore_rect.or(fallback) {
                            let _ = self.writer.write(
                                window_id,
                                WriteIntent {
                                    frame: rect,
                                    kind: WriteKind::Place {
                                        transition: TransitionKind::Instant,
                                        reach: Reach::Visible,
                                        clamping: true,
                                        pid: None,
                                        interactive: false,
                                        axes: WriteAxes::Full,
                                    },
                                },
                            );
                        }
                    }
                }
                self.clear_tiling_presentation();
            }
            EngineCommandResult::ToggledFloating { layer: Some(layer) } => {
                if layer == spool_domain::WindowClass::Floating
                    && self.desktop_io_enabled
                    && let Some((window_id, restore_rect)) = toggle_floating_restore
                    && let Some(rect) = restore_rect
                        .or_else(|| self.target_display().map(|display| display.visible_frame))
                {
                    let _ = self.writer.write(
                        window_id,
                        WriteIntent {
                            frame: rect,
                            kind: WriteKind::Place {
                                transition: TransitionKind::Instant,
                                reach: Reach::Visible,
                                clamping: true,
                                pid: None,
                                interactive: false,
                                axes: WriteAxes::Full,
                            },
                        },
                    );
                }
                self.apply_reflow_layout();
                self.retain_managed_standins();
                self.present_adopted_focus(self.focused_window_id(), self.spaces.focus_owner());
            }
            EngineCommandResult::ToggledFloating { layer: None } => {
                self.present_backdrop();
            }
            EngineCommandResult::Focused {
                command,
                focused_window,
                owner,
                changed,
            } => {
                let apply_focus = changed
                    || matches!(
                        command,
                        spool_domain::FocusCommand::Floating | spool_domain::FocusCommand::Tiling
                    );
                if apply_focus {
                    self.present_adopted_focus(focused_window, owner);
                }
            }
            EngineCommandResult::Swapped { outcome } => {
                if matches!(outcome, ContainerSwapOutcome::Swapped { .. }) {
                    self.apply_current_layout_for_swap();
                }
            }
            EngineCommandResult::Inserted { outcome: Ok(_) } => self.apply_current_layout(),
            EngineCommandResult::Inserted { outcome: Err(_) } => {}
            EngineCommandResult::SlotProfileEdited {
                outcome: spool_domain::SlotProfileEditOutcome::Applied,
            } => {
                self.apply_current_layout();
                self.persist_slot_profiles();
            }
            EngineCommandResult::SlotProfileEdited { outcome } => {
                if let Some(action) = ratio_shortcut {
                    self.report_layout_ratio_no_op(action, outcome);
                }
            }
            EngineCommandResult::Paused { .. } => {}
        }
        result
    }

    pub(crate) fn move_floating(&mut self, direction: FocusDirection) -> Option<GeometryOutcome> {
        self.apply_floating_geometry(direction, false)
    }

    pub(crate) fn resize_floating(&mut self, direction: FocusDirection) -> Option<GeometryOutcome> {
        self.apply_floating_geometry(direction, true)
    }

    pub(crate) fn execute_directional_hotkey(
        &mut self,
        direction: FocusDirection,
    ) -> DirectionalHotkeyOutcome {
        // Floating and no-focus branches never run a layout command, so this
        // entry point must clear the deferral itself instead of inheriting the
        // previous command's flag through `layout_deferred()`.
        self.layout_deferred = false;
        match self.spaces.focus_owner() {
            FocusOwner::Floating(_) => {
                let step = self.spaces.config().floating_move_step;
                let (dx, dy) = FloatingGeometry::directional_offset(direction, step);
                DirectionalHotkeyOutcome::FloatingMove(self.move_floating_by(dx, dy))
            }
            FocusOwner::Tiling(_) => match self.execute(EngineCommand::Swap(direction)) {
                EngineCommandResult::Swapped { outcome } => {
                    DirectionalHotkeyOutcome::Swapped(outcome)
                }
                EngineCommandResult::Paused { reason } => DirectionalHotkeyOutcome::Paused(reason),
                _ => DirectionalHotkeyOutcome::UnexpectedResult,
            },
            FocusOwner::None => DirectionalHotkeyOutcome::NoFocus,
        }
    }

    pub(crate) fn switch_space_target(&mut self, target: SpaceTarget) -> SpaceSwitchCommandOutcome {
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("display inventory unreadable", error.to_string());
                return SpaceSwitchCommandOutcome::Failed;
            }
        };
        let Some(focus_display) = self.focus_display(&displays) else {
            return SpaceSwitchCommandOutcome::Failed;
        };
        let Some(resolved) = resolve_space_target(&displays, &focus_display.id, &target) else {
            if let SpaceTarget::Index(index) = &target {
                self.report_space_index_out_of_range(&focus_display, *index);
            }
            return SpaceSwitchCommandOutcome::Failed;
        };
        if self.spaces.current_space() == Some(resolved.space)
            && resolved.display.current_space == Some(resolved.space)
        {
            self.focus_guard.focus_display_id = Some(resolved.display.id.clone());
            // The display is confirmed at the target: nothing of ours is in
            // flight toward elsewhere, so no later switch may chain from a
            // stale in-flight origin.
            self.space_switch.in_flight_switch_target = None;
            return SpaceSwitchCommandOutcome::Noop;
        }
        if let Err(outcome) = self.switch_display_to_space(resolved.space, &resolved.display) {
            // The platform switch is gesture-only on purpose: the private
            // current-Space write is what left two Spaces composited, so
            // there is no fallback that could paper this failure over.
            return SpaceSwitchCommandOutcome::from(outcome);
        }
        if self.pending_switch_supersedes(resolved.space, &displays, &focus_display.id) {
            // A newer, *different* switch target is waiting in the override
            // slot: skip this switch's layout/activation tail for a Space the
            // user is already leaving (ADR-0039 revision). The platform
            // switch itself was readback-confirmed, so the outcome is still
            // Switched; the pending dispatch applies layout and activation
            // for its own target. A pending request for the *same* Space
            // keeps the tail — the user is staying here.
            return SpaceSwitchCommandOutcome::Switched;
        }
        self.apply_layout_for(&resolved.display, spool_domain::PassOrigin::Background);
        self.refresh_visible_split_handles();
        self.retain_managed_standins();
        self.sync_standin_visibility_from_current_displays();
        match self.try_activate_focused_container(resolved.space, "space switch activation refused")
        {
            Ok(true) => self.focus_guard.suppressed_system_focus = None,
            Ok(false) => {
                let focused = self
                    .desktop
                    .focused_window()
                    .ok()
                    .flatten()
                    .map(|window| window.id());
                let pointer = self.desktop.pointer_location().unwrap_or_default();
                self.focus_guard.suppressed_system_focus =
                    focused.map(|window_id| (window_id, pointer));
            }
            Err(()) => return SpaceSwitchCommandOutcome::SwitchedFocusFailed,
        }
        SpaceSwitchCommandOutcome::Switched
    }
}
