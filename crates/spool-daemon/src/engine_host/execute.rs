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

/// Whether one command resolves a Focus Owner from the system before it runs.
fn command_needs_focus(command: &EngineCommand) -> bool {
    matches!(
        command,
        EngineCommand::ToggleFloating
            | EngineCommand::Focus { .. }
            | EngineCommand::Swap(_)
            | EngineCommand::InsertFocused(_)
            | EngineCommand::AdjustLayoutRatio(_)
    )
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn execute(&mut self, command: EngineCommand) -> EngineCommandResult {
        self.layout_deferred = false;
        // While the current Space is maximizing, tiling navigation and every
        // layout edit are no-ops: the ordinary tree is parked behind the
        // maximized window and must not move until Maximize exits.
        if self.spaces.is_maximizing()
            && let Some(result) = self.maximized_layout_noop(&command)
        {
            return result;
        }
        // A command that needs a Focus Owner resolves it from the system now.
        // The engine keeps no focus, so an unreadable read, no focused window,
        // or a focused window this Space does not manage refuses the command
        // and leaves one bounded diagnostic instead of acting on an old value.
        let command_focus = if command_needs_focus(&command) {
            match self.resolve_command_focus(&command) {
                Some(focus) => Some(focus),
                None => return self.refused_command_result(&command),
            }
        } else {
            None
        };
        let focus = command_focus.unwrap_or(FocusOwner::None);
        match command {
            EngineCommand::EnterFullscreen => return self.execute_enter_fullscreen(),
            EngineCommand::ExitFullscreen => return self.execute_exit_fullscreen(),
            EngineCommand::ToggleFullscreen => return self.execute_toggle_fullscreen(),
            EngineCommand::CloseWindow => return self.execute_close_window(),
            EngineCommand::QuitApp => return self.execute_quit_app(),
            _ => {}
        }
        if matches!(command, EngineCommand::Maximize) {
            let result = self.execute_maximize();
            // Maximize changes only here, and this is the press that changed
            // it: the outcome says which way, and `Unsupported` owes no hint.
            if let EngineCommandResult::Maximized { outcome } = result {
                match outcome {
                    MaximizeOutcome::Entered => self.announce_maximize_toggle(true),
                    MaximizeOutcome::Exited => self.announce_maximize_toggle(false),
                    MaximizeOutcome::NoFocusedWindow | MaximizeOutcome::Unsupported => {}
                }
            }
            return result;
        }
        if matches!(command, EngineCommand::Toggle) && self.facts.tiling_enabled() {
            self.exit_maximize_in_all_spaces();
        }
        if self.floating_geometry_settling {
            return match command {
                EngineCommand::Maximize => EngineCommandResult::Maximized {
                    outcome: MaximizeOutcome::Unsupported,
                },
                EngineCommand::EnterFullscreen
                | EngineCommand::ExitFullscreen
                | EngineCommand::ToggleFullscreen => EngineCommandResult::Fullscreen {
                    outcome: FullscreenOutcome::Unsupported,
                },
                EngineCommand::CloseWindow => EngineCommandResult::CloseWindow {
                    outcome: CloseWindowOutcome::Unsupported,
                },
                EngineCommand::QuitApp => EngineCommandResult::QuitApp {
                    outcome: QuitAppOutcome::Unsupported,
                },
                EngineCommand::Toggle => EngineCommandResult::Toggled {
                    tiling_enabled: self.facts.tiling_enabled(),
                },
                EngineCommand::ToggleFloating => {
                    EngineCommandResult::ToggledFloating { layer: None }
                }
                EngineCommand::Focus { command, .. } => EngineCommandResult::Focused {
                    command,
                    owner: focus,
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
                let fallback = self.target_display().map(|display| display.visible_frame);
                self.spaces
                    .parked_window_ids()
                    .into_iter()
                    .filter_map(|window_id| {
                        let proxy_rect = self
                            .standins
                            .stand_in_rect(window_id)
                            .or_else(|| {
                                self.spaces
                                    .window_space(window_id)
                                    .and_then(|space| self.spaces.layout_memory_for_space(space))
                                    .and_then(|memory| memory.interaction_rect(window_id))
                            })
                            .or(fallback)?;
                        let target_rect =
                            self.proxy_release_target_rect(window_id, proxy_rect, fallback);
                        Some((window_id, proxy_rect, target_rect))
                    })
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
        let toggle_floating_restore = if matches!(command, EngineCommand::ToggleFloating) {
            let fallback = self.target_display().map(|display| display.visible_frame);
            self.spaces.current_view().and_then(|view| {
                if view
                    .focus_owner(self.focus_event())
                    .floating_window_id()
                    .is_some()
                {
                    return None;
                }
                let window_id = focus
                    .tiling_window_id()
                    .or_else(|| view.window_chain().window_ids().first().copied())?;
                view.layout_memory()
                    .parks_real_window(window_id)
                    .then(|| {
                        let proxy_rect = self
                            .standins
                            .stand_in_rect(window_id)
                            .or_else(|| view.layout_memory().interaction_rect(window_id))
                            .or(fallback)?;
                        let target_rect =
                            self.proxy_release_target_rect(window_id, proxy_rect, fallback);
                        Some((window_id, proxy_rect, target_rect))
                    })
                    .flatten()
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
                None => self.facts.execute(&mut self.spaces, command, focus),
            }
        } else {
            self.facts.execute(&mut self.spaces, command, focus)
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
            } => {
                self.retile_and_apply();
                self.announce_tiling_toggle(true);
            }
            EngineCommandResult::Toggled {
                tiling_enabled: false,
            } => {
                if self.desktop_io_enabled {
                    let now = Instant::now();
                    for (window_id, proxy_rect, target_rect) in toggle_parked_restore {
                        self.begin_proxy_release_animation(window_id, proxy_rect, target_rect, now);
                    }
                }
                self.clear_tiling_presentation();
                // After the clear: the pause presentation retires every
                // transient layer, and the hint describes the state the user
                // now has.
                self.announce_tiling_toggle(false);
            }
            EngineCommandResult::ToggledFloating { layer: Some(layer) } => {
                let toggled = command_focus.and_then(|focus| {
                    focus
                        .tiling_window_id()
                        .or_else(|| focus.floating_window_id())
                });
                if layer == spool_domain::WindowClass::Tiled
                    && self.desktop_io_enabled
                    && let Some(window_id) = toggled
                    && let Some(surface) = self.active_surface(window_id)
                    && let Some(live_frame) =
                        self.desktop.window_server_frame(surface).or_else(|| {
                            self.desktop
                                .live_window(surface)
                                .ok()
                                .flatten()
                                .and_then(|live| live.frame)
                        })
                    && let Some(space) = self.spaces.current_space()
                    && let Some(memory) = self.spaces.layout_memory_mut_for_space(Some(space))
                {
                    memory.record_live_frame(window_id, live_frame);
                }
                self.apply_reflow_layout();
                if layer == spool_domain::WindowClass::Floating
                    && self.desktop_io_enabled
                    && let Some((window_id, proxy_rect, target_rect)) = toggle_floating_restore
                {
                    self.begin_proxy_release_animation(
                        window_id,
                        proxy_rect,
                        target_rect,
                        Instant::now(),
                    );
                    self.standins.order_in_standin(window_id);
                } else if layer == spool_domain::WindowClass::Tiled
                    && let Some(window_id) = toggled
                {
                    self.standins.order_in_standin(window_id);
                }
                self.retain_managed_standins();
                let owner = match (layer, toggled) {
                    (WindowClass::Floating, Some(window_id)) => FocusOwner::Floating(window_id),
                    (WindowClass::Tiled, Some(window_id)) => FocusOwner::Tiling(window_id),
                    _ => FocusOwner::None,
                };
                self.present_adopted_focus(
                    toggled.and_then(|window_id| self.active_surface(window_id)),
                    owner,
                );
                if layer == spool_domain::WindowClass::Floating {
                    self.raise_floating_windows();
                }
                // The e2e fake desktop reports the window this command just
                // activated; desktop IO being off is exactly why nothing else
                // would.
                #[cfg(debug_assertions)]
                if let Some(window_id) = toggled {
                    self.note_e2e_live_focus(self.active_surface(window_id));
                }
                // The layer really changed: `Some(layer)` is the toggle's own
                // outcome, never a guess.
                self.announce_window_layer(Some(layer));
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
                    let surface_focus = focused_window;
                    self.present_adopted_focus(
                        surface_focus.and_then(|logical| self.active_surface(logical)),
                        owner,
                    );
                    // Same fixture rule as the seed: a focus command that moved
                    // the focus is the one that tells the fake desktop.
                    #[cfg(debug_assertions)]
                    self.note_e2e_live_focus(
                        surface_focus.and_then(|logical| self.active_surface(logical)),
                    );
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
                // Only the preset cycle announces its value; grow/shrink and
                // the profile resets have their own direct consequences.
                if ratio_shortcut == Some(spool_domain::LayoutRatioAction::Cycle) {
                    self.announce_ratio_cycle(focus);
                }
            }
            EngineCommandResult::SlotProfileEdited { outcome } => {
                if let Some(action) = ratio_shortcut {
                    self.report_layout_ratio_no_op(action, outcome);
                }
            }
            EngineCommandResult::Paused { .. } => {}
            EngineCommandResult::Fullscreen { .. }
            | EngineCommandResult::CloseWindow { .. }
            | EngineCommandResult::QuitApp { .. } => {}
        }
        result
    }

    /// The no-op result a refused focus command reports. It names no window
    /// because the engine is not acting on one.
    fn refused_command_result(&self, command: &EngineCommand) -> EngineCommandResult {
        match command {
            EngineCommand::Focus { command, .. } => EngineCommandResult::Focused {
                command: *command,
                owner: FocusOwner::None,
                focused_window: None,
                changed: false,
            },
            EngineCommand::ToggleFloating => EngineCommandResult::ToggledFloating { layer: None },
            EngineCommand::Swap(_) => EngineCommandResult::Swapped {
                outcome: ContainerSwapOutcome::Rejected(ContainerSwapRejection::NoFocusedContainer),
            },
            EngineCommand::InsertFocused(_) => EngineCommandResult::Inserted {
                outcome: Err(spool_domain::WindowInsertError::NoFocusedWindow),
            },
            EngineCommand::AdjustLayoutRatio(_) => EngineCommandResult::SlotProfileEdited {
                outcome: spool_domain::SlotProfileEditOutcome::NoFocusedTilingWindow,
            },
            _ => EngineCommandResult::Paused {
                reason: spool_domain::PauseReason::StageManager,
            },
        }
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
        // Directional navigation, swap and movement are no-ops while Maximize
        // owns the layout.
        if self.spaces.is_maximizing() {
            return DirectionalHotkeyOutcome::NoFocus;
        }
        let Some(focus) = self.resolve_command_focus(&EngineCommand::Swap(direction)) else {
            return DirectionalHotkeyOutcome::NoFocus;
        };
        match focus {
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
        let Some(resolved) = spool_domain::resolve_space_target_from(
            &displays,
            &focus_display.id,
            &target,
            self.space_switch.in_flight_switch_target,
        ) else {
            if let SpaceTarget::Index(index) = &target {
                self.report_space_index_out_of_range(&focus_display, *index);
            }
            return SpaceSwitchCommandOutcome::Failed;
        };
        if self.space_switch.in_flight_switch_target.is_none()
            && self.spaces.current_space() == Some(resolved.space)
            && resolved.display.current_space == Some(resolved.space)
        {
            self.focus_guard.focus_display_id = Some(resolved.display.id.clone());
            // The display is confirmed at the target: nothing of ours is in
            // flight toward elsewhere, so no later switch may chain from a
            // stale in-flight origin.
            self.space_switch.in_flight_switch_target = None;
            return SpaceSwitchCommandOutcome::Noop;
        }
        // The hint goes out before the gesture is dispatched: the platform
        // switch blocks on its own readback (~250–600ms) and the reconcile
        // that follows is gated on the AX snapshot, so announcing after it
        // would put the Toast behind the transition it describes. The edge is
        // advanced optimistically, so the `SpaceChanged` landing for this
        // target is already announced and stays silent.
        let previous_toast_edge =
            self.announce_space_switch_intent(&resolved.display, resolved.space);
        if let Err(outcome) = self.switch_display_to_space(resolved.space, &resolved.display) {
            // The platform switch is gesture-only on purpose: the private
            // current-Space write is what left two Spaces composited, so
            // there is no fallback that could paper this failure over. A
            // refused switch did not move the user, so put the dedupe edge
            // back and let the next attempt at this Space be a landing again.
            // `Superseded` is not a refusal: the gesture was posted and a
            // newer request owns the visible outcome, so its edge stays at
            // the newest announced target.
            if outcome != SpaceSwitchOutcome::Superseded {
                self.space_toast.restore(previous_toast_edge);
            }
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
        // Nothing about the system focus is recorded here: this engine
        // activated what the switch target's Space resolves to, and its own
        // `FocusChanged` will carry the fact. A refusal still fails the switch.
        match self.try_activate_focused_container(resolved.space, "space switch activation refused")
        {
            Ok(_) => {}
            Err(()) => return SpaceSwitchCommandOutcome::SwitchedFocusFailed,
        }
        SpaceSwitchCommandOutcome::Switched
    }
}
