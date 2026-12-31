use super::*;
use slat_platform_api::ToastText;
use slat_platform_api::legacy::{CreateSpaceOutcome, DestroySpaceOutcome, MoveSpaceOutcome};

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// The no-op result a refused focus command reports. It names no window
    /// because the engine is not acting on one.
    pub(super) fn refused_command_result(&self, command: &EngineCommand) -> EngineCommandResult {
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
                outcome: Err(slat_platform_api::legacy::WindowInsertError::NoFocusedWindow),
            },
            EngineCommand::AdjustLayoutRatio(_) => EngineCommandResult::SlotProfileEdited {
                outcome: slat_platform_api::legacy::SlotProfileEditOutcome::NoFocusedTilingWindow,
            },
            _ => EngineCommandResult::Paused {
                reason: slat_platform_api::legacy::PauseReason::StageManager,
            },
        }
    }

    pub(super) fn announce_command_result_refusal(
        &mut self,
        result: &EngineCommandResult,
        ratio_shortcut: Option<LayoutRatioAction>,
    ) {
        let toast = match result {
            EngineCommandResult::Maximized { outcome } => ToastText::maximize_refused(*outcome),
            EngineCommandResult::ToggledFloating { layer: None } => {
                Some(ToastText::window_layer_refused())
            }
            EngineCommandResult::Focused {
                command,
                focused_window,
                changed,
                ..
            } => {
                let layer_jump = matches!(
                    command,
                    slat_platform_api::legacy::FocusCommand::Floating
                        | slat_platform_api::legacy::FocusCommand::Tiling
                );
                let refused = if layer_jump {
                    focused_window.is_none()
                } else {
                    !*changed
                };
                refused.then(|| ToastText::focus_refused(*command, self.spaces.is_maximizing()))
            }
            EngineCommandResult::Swapped {
                outcome: ContainerSwapOutcome::Rejected(rejection),
            } => Some(ToastText::swap_refused(*rejection)),
            EngineCommandResult::SlotProfileEdited { outcome } if ratio_shortcut.is_some() => {
                ToastText::ratio_edit_refused(*outcome)
            }
            EngineCommandResult::Inserted { outcome: Err(err) } => {
                Some(ToastText::insert_refused(*err))
            }
            EngineCommandResult::Fullscreen { outcome } => ToastText::fullscreen_refused(*outcome),
            EngineCommandResult::CloseWindow { outcome } => {
                ToastText::close_window_refused(*outcome)
            }
            EngineCommandResult::QuitApp { outcome } => ToastText::quit_app_refused(*outcome),
            EngineCommandResult::Paused { reason } => Some(ToastText::pause(*reason)),
            _ => None,
        };
        if let Some(toast) = toast {
            self.announce_toast(&toast);
        }
    }

    pub(super) fn announce_floating_move_outcome(
        &mut self,
        outcome: FloatingMoveOutcome,
    ) -> FloatingMoveOutcome {
        if let Some(toast) = ToastText::floating_move_refused(outcome) {
            self.announce_toast(&toast);
        }
        outcome
    }

    pub(super) fn announce_container_move_outcome(
        &mut self,
        outcome: ContainerMoveOutcome,
    ) -> ContainerMoveOutcome {
        if let Some(toast) = ToastText::container_move_refused(outcome) {
            self.announce_toast(&toast);
        }
        outcome
    }

    pub(super) fn announce_space_target_unavailable(&mut self, target: &SpaceTarget) {
        self.announce_toast(&ToastText::space_target_unavailable(target));
    }

    pub(super) fn announce_space_switch_outcome(
        &mut self,
        outcome: SpaceSwitchCommandOutcome,
    ) -> SpaceSwitchCommandOutcome {
        if let Some(toast) = ToastText::space_switch_refused(outcome) {
            self.announce_toast(&toast);
        }
        outcome
    }

    pub(super) fn announce_display_focus_outcome(
        &mut self,
        outcome: DisplayFocusOutcome,
    ) -> DisplayFocusOutcome {
        if let Some(toast) = ToastText::display_focus_refused(outcome) {
            self.announce_toast(&toast);
        }
        outcome
    }

    pub(super) fn announce_space_create_outcome(
        &mut self,
        outcome: CreateSpaceOutcome,
    ) -> CreateSpaceOutcome {
        if let Some(toast) = ToastText::space_create_refused(outcome) {
            self.announce_toast(&toast);
        }
        outcome
    }

    pub(super) fn announce_space_destroy_outcome(
        &mut self,
        outcome: DestroySpaceOutcome,
    ) -> DestroySpaceOutcome {
        if let Some(toast) = ToastText::space_destroy_refused(outcome) {
            self.announce_toast(&toast);
        }
        outcome
    }

    pub(super) fn announce_space_move_outcome(
        &mut self,
        outcome: MoveSpaceOutcome,
    ) -> MoveSpaceOutcome {
        if let Some(toast) = ToastText::space_move_refused(outcome) {
            self.announce_toast(&toast);
        }
        outcome
    }
}
