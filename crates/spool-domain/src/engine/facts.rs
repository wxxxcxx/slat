use super::types::{
    CloseWindowOutcome, EngineCommand, EngineCommandResult, FullscreenOutcome, MaximizeOutcome,
    PauseReason, QuitAppOutcome,
};
use crate::{
    FocusOwner, KnownSpaces, LiveWindow, LiveWindowReconcileOutcome, LogicalWindowId, Rect,
};

/// The engine's facts: the global tiling switch, the Stage Manager pause and
/// the screen bounds commands use when they carry no geometry.
///
/// Per-Space state — Window Chain, Slot Profile, Floating Layer, Focus Owner,
/// `user_floating` and Layout Memory — lives in [`KnownSpaces`] and nowhere
/// else. Every per-Space read and write goes through a [`KnownSpaces`]
/// behavior operation, so there is no mutable accessor for a Known Space's
/// state; these facts are the only state the interpreter keeps for itself.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineFacts {
    tiling_enabled: bool,
    pause_reason: Option<PauseReason>,
    screen_bounds: Rect,
}

impl Default for EngineFacts {
    fn default() -> Self {
        Self::new()
    }
}

impl EngineFacts {
    pub fn new() -> Self {
        Self {
            tiling_enabled: true,
            pause_reason: None,
            screen_bounds: Rect::default(),
        }
    }

    pub const fn tiling_enabled(&self) -> bool {
        self.tiling_enabled
    }

    pub const fn effective_tiling_enabled(&self) -> bool {
        self.tiling_enabled && self.pause_reason.is_none()
    }

    pub const fn pause_reason(&self) -> Option<PauseReason> {
        self.pause_reason
    }

    /// Applies one stable Stage Manager fact. Returns whether the pause state
    /// changed, so repeated NSWorkspace notifications remain idempotent.
    pub fn set_stage_manager_enabled(&mut self, enabled: bool) -> bool {
        let next = enabled.then_some(PauseReason::StageManager);
        if self.pause_reason == next {
            return false;
        }
        self.pause_reason = next;
        true
    }

    /// Runs one user command against `spaces`.
    ///
    /// `focus` is the Focus Owner the caller resolved from a live system read
    /// when the command started; commands never read a stored focus, because
    /// the engine does not keep one. Every per-Space read and write goes
    /// through a [`KnownSpaces`] behavior operation. The only facts this method
    /// keeps for itself are the engine-level ones: the global tiling switch and
    /// the screen bounds a command carries no geometry for.
    pub fn execute(
        &mut self,
        spaces: &mut KnownSpaces,
        command: EngineCommand,
        focus: FocusOwner,
    ) -> EngineCommandResult {
        if let Some(reason) = self.pause_reason
            && !matches!(
                command,
                EngineCommand::Toggle
                    | EngineCommand::Maximize
                    | EngineCommand::EnterFullscreen
                    | EngineCommand::ExitFullscreen
                    | EngineCommand::ToggleFullscreen
                    | EngineCommand::CloseWindow
                    | EngineCommand::QuitApp
            )
        {
            return EngineCommandResult::Paused { reason };
        }
        match command {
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
            EngineCommand::Toggle => {
                self.tiling_enabled = !self.tiling_enabled;
                if !self.tiling_enabled {
                    spaces.clear_all_layout_memory();
                    // Monocle is a tiling display mode: switching tiling off
                    // retires it with the rest of the transient layout state.
                    spaces.clear_all_monocle();
                }
                EngineCommandResult::Toggled {
                    tiling_enabled: self.tiling_enabled,
                }
            }
            EngineCommand::ToggleFloating => EngineCommandResult::ToggledFloating {
                layer: spaces.toggle_floating(self.screen_bounds, focus),
            },
            EngineCommand::Focus {
                command,
                floating_entry,
            } => {
                let outcome = spaces.focus_command(command, floating_entry, focus);
                let owner = outcome.map(|outcome| outcome.owner).unwrap_or(focus);
                let changed = outcome.is_some_and(|outcome| outcome.changed);
                EngineCommandResult::Focused {
                    command,
                    owner,
                    focused_window: match owner {
                        FocusOwner::Tiling(window_id) | FocusOwner::Floating(window_id) => {
                            Some(window_id)
                        }
                        FocusOwner::None => None,
                    },
                    changed,
                }
            }
            EngineCommand::Swap(direction) => EngineCommandResult::Swapped {
                outcome: spaces.swap_focused(direction, focus),
            },
            EngineCommand::SwapContainers {
                container_a,
                container_b,
            } => EngineCommandResult::Swapped {
                outcome: spaces.swap_containers(container_a, container_b),
            },
            EngineCommand::Insert { window_id, slot } => EngineCommandResult::Inserted {
                outcome: spaces.insert_window(window_id, slot),
            },
            EngineCommand::InsertFocused(edge) => EngineCommandResult::Inserted {
                outcome: spaces.insert_focused_at_edge(edge, focus),
            },
            EngineCommand::SetSlotProfileRatio { slot, ratio } => {
                EngineCommandResult::SlotProfileEdited {
                    outcome: spaces.set_current_slot_ratio(slot, ratio),
                }
            }
            EngineCommand::AdjustLayoutRatio(action) => EngineCommandResult::SlotProfileEdited {
                outcome: spaces.adjust_focused_layout_ratio(action, focus),
            },
            EngineCommand::ResetSlotProfile => EngineCommandResult::SlotProfileEdited {
                outcome: spaces.reset_current_slot_profile(),
            },
            EngineCommand::UndoSlotProfileReset => EngineCommandResult::SlotProfileEdited {
                outcome: spaces.undo_current_slot_profile_reset(),
            },
        }
    }

    pub fn retile(
        &mut self,
        spaces: &mut KnownSpaces,
        window_ids: &[LogicalWindowId],
        screen_bounds: Rect,
    ) {
        self.screen_bounds = screen_bounds;
        spaces.retile(window_ids, screen_bounds);
    }

    pub fn insert_dwindle(
        &mut self,
        spaces: &mut KnownSpaces,
        window_ids: &[LogicalWindowId],
        screen_bounds: Rect,
    ) {
        self.screen_bounds = screen_bounds;
        spaces.insert_dwindle(window_ids, screen_bounds);
    }

    pub fn reconcile_live_windows(
        &mut self,
        spaces: &mut KnownSpaces,
        live_windows: &[LiveWindow],
        screen_bounds: Rect,
        focus: FocusOwner,
    ) -> Vec<LiveWindowReconcileOutcome> {
        self.screen_bounds = screen_bounds;
        spaces.reconcile_live_windows(live_windows, screen_bounds, focus)
    }
}
