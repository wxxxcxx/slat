//! Pure Space switching, cross-Space/cross-display window moves, and Space
//! lifecycle commands for [`CoreMachine`].
//!
//! ADR-0039 in-flight step accumulation and cross-Space membership readback
//! live strictly below this boundary in the platform layer.

use super::{CommandOutcome, CommandRejection, CoreMachine, Effect, FocusSnapshot};
use crate::{
    DestroySpaceOutcome, DestroySpaceTarget, DisplayInfo, DisplayTarget, LogicalWindowId,
    MoveSpaceOutcome, MoveSpaceTarget, SpaceTarget, current_space_is_fullscreen, focus_display,
    plan_destroy_space, plan_move_space, resolve_display_target, resolve_space_target,
};

impl CoreMachine {
    pub(super) fn cmd_switch_space(
        &self,
        target: &SpaceTarget,
        snapshot: &FocusSnapshot,
    ) -> (CommandOutcome, Vec<Effect>) {
        let Some((infos, current_display)) = self.focus_display_info(snapshot) else {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        };
        let Some(resolved) = resolve_space_target(&infos, &current_display.id, target) else {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        };
        if self.active_space == Some(resolved.space)
            && resolved.display.current_space == Some(resolved.space)
        {
            return (CommandOutcome::Applied { changed: false }, Vec::new());
        }
        (
            CommandOutcome::Applied { changed: true },
            vec![Effect::SwitchSpace {
                display: resolved.display.id,
                target: resolved.space,
            }],
        )
    }

    pub(super) fn cmd_move_to_space(
        &self,
        target: &SpaceTarget,
        follow: bool,
        snapshot: &FocusSnapshot,
    ) -> (CommandOutcome, Vec<Effect>) {
        let Some(window_id) = snapshot.window else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoFocusedWindow),
                Vec::new(),
            );
        };
        let Some(facts) = self.windows.get(&window_id) else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoFocusedWindow),
                Vec::new(),
            );
        };
        let Some((infos, current_display)) = self.focus_display_info(snapshot) else {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        };
        let Some(resolved) = resolve_space_target(&infos, &current_display.id, target) else {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        };
        if facts.space == resolved.space {
            return (
                CommandOutcome::Rejected(CommandRejection::AlreadyInState),
                Vec::new(),
            );
        }
        let mut effects = vec![Effect::MoveToSpace {
            id: window_id,
            space: resolved.space,
        }];
        if follow {
            effects.push(Effect::SwitchSpace {
                display: resolved.display.id,
                target: resolved.space,
            });
        }
        (CommandOutcome::Applied { changed: true }, effects)
    }

    pub(super) fn cmd_move_to_display(
        &self,
        target: &DisplayTarget,
        follow: bool,
        snapshot: &FocusSnapshot,
    ) -> (CommandOutcome, Vec<Effect>) {
        let Some(window_id) = snapshot.window else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoFocusedWindow),
                Vec::new(),
            );
        };
        let Some(facts) = self.windows.get(&window_id) else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoFocusedWindow),
                Vec::new(),
            );
        };
        let Some((infos, current_display)) = self.focus_display_info(snapshot) else {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        };
        let Some(target_display) = resolve_display_target(&infos, &current_display.id, target)
        else {
            let reason = match target {
                DisplayTarget::Direction(_) => CommandRejection::NoNeighbour,
                DisplayTarget::Id(_) => CommandRejection::InvalidTarget,
            };
            return (CommandOutcome::Rejected(reason), Vec::new());
        };
        if current_space_is_fullscreen(&target_display) {
            return (
                CommandOutcome::Rejected(CommandRejection::Unsupported),
                Vec::new(),
            );
        }
        let Some(target_space) = target_display.current_space else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoActiveSpace),
                Vec::new(),
            );
        };
        if facts.space == target_space {
            return (
                CommandOutcome::Rejected(CommandRejection::AlreadyInState),
                Vec::new(),
            );
        }
        let mut effects = vec![Effect::MoveToSpace {
            id: window_id,
            space: target_space,
        }];
        if follow {
            effects.push(Effect::Focus { id: window_id });
            effects.push(Effect::Raise { id: window_id });
        }
        (CommandOutcome::Applied { changed: true }, effects)
    }

    pub(super) fn cmd_create_space(
        &self,
        snapshot: &FocusSnapshot,
    ) -> (CommandOutcome, Vec<Effect>) {
        let Some((_, display)) = self.focus_display_info(snapshot) else {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        };
        (
            CommandOutcome::Applied { changed: true },
            vec![Effect::CreateSpace {
                display: display.id,
            }],
        )
    }

    pub(super) fn cmd_destroy_space(
        &self,
        target: DestroySpaceTarget,
        snapshot: &FocusSnapshot,
    ) -> (CommandOutcome, Vec<Effect>) {
        let Some((_, display)) = self.focus_display_info(snapshot) else {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        };
        let spaces = display.spaces.as_deref().unwrap_or(&[]);
        match plan_destroy_space(spaces, display.current_space, target) {
            Ok((space, _)) => (
                CommandOutcome::Applied { changed: true },
                vec![Effect::DestroySpace { space }],
            ),
            Err(DestroySpaceOutcome::Refused) => (
                CommandOutcome::Rejected(CommandRejection::CannotDestroyLastSpace),
                Vec::new(),
            ),
            Err(_) => (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            ),
        }
    }

    pub(super) fn cmd_move_space(
        &self,
        target: MoveSpaceTarget,
        snapshot: &FocusSnapshot,
    ) -> (CommandOutcome, Vec<Effect>) {
        let Some((_, display)) = self.focus_display_info(snapshot) else {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        };
        let spaces = display.spaces.as_deref().unwrap_or(&[]);
        match plan_move_space(spaces, display.current_space, target) {
            Ok((space, target_index)) => (
                CommandOutcome::Applied { changed: true },
                vec![Effect::MoveSpace {
                    space,
                    target_index,
                }],
            ),
            Err(MoveSpaceOutcome::NoChange(_)) => {
                (CommandOutcome::Applied { changed: false }, Vec::new())
            }
            Err(MoveSpaceOutcome::Refused) => (
                CommandOutcome::Rejected(CommandRejection::Unsupported),
                Vec::new(),
            ),
            Err(_) => (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            ),
        }
    }

    fn focus_display_info(
        &self,
        snapshot: &FocusSnapshot,
    ) -> Option<(Vec<DisplayInfo>, DisplayInfo)> {
        if self.displays.is_empty() {
            return None;
        }
        let infos: Vec<DisplayInfo> = self
            .displays
            .iter()
            .map(super::DisplayTopology::to_display_info)
            .collect();
        let focused_spaces = snapshot
            .window
            .and_then(|id: LogicalWindowId| self.windows.get(&id))
            .map(|facts| [facts.space]);
        let remembered = snapshot
            .active_display
            .as_ref()
            .or(self.active_display.as_ref());
        let display =
            focus_display(&infos, focused_spaces.as_ref().map(|s| &s[..]), remembered)?.clone();
        Some((infos, display))
    }
}
