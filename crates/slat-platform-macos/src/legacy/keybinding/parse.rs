use super::action::HotkeyAction;
use super::command::{HotkeyCommand, HotkeyCommandError};
use crate::legacy::{
    DestroySpaceTarget, DisplayId, DisplayTarget, FocusCommand, FocusDirection, LayoutRatioAction,
    MoveSpaceTarget, SpaceId, SpaceStep, SpaceTarget,
};

impl HotkeyCommand {
    pub fn from_parts(
        action: HotkeyAction,
        direction: Option<&str>,
        space_id: Option<&str>,
        index: Option<usize>,
        display_id: Option<&str>,
        follow: Option<bool>,
    ) -> Result<Self, HotkeyCommandError> {
        Self::from_parts_with_wrap(action, direction, space_id, index, display_id, follow, None)
    }

    pub fn from_parts_with_wrap(
        action: HotkeyAction,
        direction: Option<&str>,
        space_id: Option<&str>,
        index: Option<usize>,
        display_id: Option<&str>,
        follow: Option<bool>,
        wrap: Option<bool>,
    ) -> Result<Self, HotkeyCommandError> {
        if wrap.is_some()
            && !matches!(
                action,
                HotkeyAction::SwitchSpace | HotkeyAction::MoveContainerToSpace
            )
        {
            return Err(command_error(action, "does not accept wrap"));
        }
        let has_direction = direction.is_some();
        let has_space_id = space_id.is_some();
        let has_index = index.is_some();
        let has_display_id = display_id.is_some();
        let has_follow = follow.is_some();
        let no_args = || {
            reject_extra(
                action,
                has_direction,
                has_space_id,
                has_index,
                has_display_id,
                has_follow,
            )
        };
        let command = match action {
            HotkeyAction::Reconcile => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Reconcile
            }
            HotkeyAction::FocusLeft => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::Left)
            }
            HotkeyAction::FocusRight => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::Right)
            }
            HotkeyAction::FocusUp => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::Up)
            }
            HotkeyAction::FocusDown => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::Down)
            }
            HotkeyAction::FocusNext => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::Next)
            }
            HotkeyAction::FocusPrev => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::Prev)
            }
            HotkeyAction::FocusFirst => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::First)
            }
            HotkeyAction::FocusLast => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::Last)
            }
            HotkeyAction::InsertFirst => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::InsertFirst
            }
            HotkeyAction::InsertLast => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::InsertLast
            }
            HotkeyAction::ToggleTiling => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::ToggleTiling
            }
            HotkeyAction::FocusFloating => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::Floating)
            }
            HotkeyAction::FocusTiling => {
                no_args()?;
                Self::Focus(FocusCommand::Tiling)
            }
            HotkeyAction::FocusOtherLayer => {
                no_args()?;
                Self::Focus(FocusCommand::ToggleLayer)
            }
            HotkeyAction::ToggleWindowLayer => {
                no_args()?;
                Self::ToggleWindowLayer
            }
            HotkeyAction::Quit => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Quit
            }
            HotkeyAction::Swap => {
                reject_target_kinds(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                let direction = direction.and_then(tree_direction).ok_or_else(|| {
                    command_error(action, "requires direction left|right|up|down")
                })?;
                Self::Swap(direction)
            }
            HotkeyAction::SwitchSpace => {
                if has_display_id || has_follow {
                    return Err(command_error(
                        action,
                        "accepts only direction, spaceId, index, or wrap",
                    ));
                }
                let target = space_target(action, direction, space_id, index, wrap)?;
                Self::SwitchSpace(target)
            }
            HotkeyAction::MoveContainerToSpace => {
                if has_display_id {
                    return Err(command_error(action, "does not accept displayId"));
                }
                let target = space_target(action, direction, space_id, index, wrap)?;
                Self::MoveContainerToSpace {
                    target,
                    follow: follow.unwrap_or(true),
                }
            }
            HotkeyAction::CreateSpace => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::CreateSpace
            }
            HotkeyAction::DestroySpace => {
                if has_direction || has_display_id || has_follow {
                    return Err(command_error(action, "accepts only spaceId or index"));
                }
                let target = destroy_space_target(action, space_id, index)?;
                Self::DestroySpace(target)
            }
            HotkeyAction::MoveSpace => {
                if has_space_id || has_display_id || has_follow {
                    return Err(command_error(action, "accepts only direction or index"));
                }
                let target = move_space_target(action, direction, index)?;
                Self::MoveSpace(target)
            }
            HotkeyAction::FocusDisplay => {
                if has_space_id || has_index || has_follow {
                    return Err(command_error(action, "accepts only direction or displayId"));
                }
                let target = display_target(action, direction, display_id)?;
                Self::FocusDisplay(target)
            }
            HotkeyAction::MoveContainerToDisplay => {
                if has_space_id || has_index {
                    return Err(command_error(action, "does not accept spaceId or index"));
                }
                let target = display_target(action, direction, display_id)?;
                Self::MoveContainerToDisplay {
                    target,
                    follow: follow.unwrap_or(false),
                }
            }
            HotkeyAction::Maximize => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Maximize
            }
            HotkeyAction::CloseWindow | HotkeyAction::QuitApp => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                match action {
                    HotkeyAction::CloseWindow => Self::CloseWindow,
                    _ => Self::QuitApp,
                }
            }
            HotkeyAction::EnterFullscreen
            | HotkeyAction::ExitFullscreen
            | HotkeyAction::ToggleFullscreen => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                match action {
                    HotkeyAction::EnterFullscreen => Self::EnterFullscreen,
                    HotkeyAction::ExitFullscreen => Self::ExitFullscreen,
                    _ => Self::ToggleFullscreen,
                }
            }
            HotkeyAction::LayoutRatioCycle => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::LayoutRatio(LayoutRatioAction::Cycle)
            }
            HotkeyAction::LayoutRatioGrow => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::LayoutRatio(LayoutRatioAction::Grow)
            }
            HotkeyAction::LayoutRatioShrink => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::LayoutRatio(LayoutRatioAction::Shrink)
            }
        };
        Ok(command)
    }
}

fn reject_extra(
    action: HotkeyAction,
    has_direction: bool,
    has_space_id: bool,
    has_index: bool,
    has_display_id: bool,
    has_follow: bool,
) -> Result<(), HotkeyCommandError> {
    if has_direction || has_space_id || has_index || has_display_id || has_follow {
        return Err(command_error(action, "does not accept target fields"));
    }
    Ok(())
}

fn reject_target_kinds(
    action: HotkeyAction,
    has_direction: bool,
    has_space_id: bool,
    has_index: bool,
    has_display_id: bool,
    has_follow: bool,
) -> Result<(), HotkeyCommandError> {
    if has_space_id || has_index || has_display_id || has_follow || !has_direction {
        return Err(command_error(
            action,
            "requires exactly one direction and no other fields",
        ));
    }
    Ok(())
}

fn space_target(
    action: HotkeyAction,
    direction: Option<&str>,
    space_id: Option<&str>,
    index: Option<usize>,
    wrap: Option<bool>,
) -> Result<SpaceTarget, HotkeyCommandError> {
    match (direction, space_id, index) {
        (Some(direction), None, None) => SpaceStep::parse(direction)
            .map(|step| SpaceTarget::step(step, wrap.unwrap_or(false)))
            .ok_or_else(|| command_error(action, "direction must be next or prev")),
        (None, Some(space_id), None) if wrap.is_none() => space_id
            .parse::<u64>()
            .map(|id| SpaceTarget::Id(SpaceId(id)))
            .map_err(|_| command_error(action, "spaceId must be an unsigned integer")),
        (None, None, Some(index)) if index > 0 && wrap.is_none() => Ok(SpaceTarget::Index(index)),
        (None, Some(_), None) | (None, None, Some(_)) if wrap.is_some() => Err(command_error(
            action,
            "wrap requires direction next or prev",
        )),
        (None, None, Some(_)) => Err(command_error(action, "index must be 1 or greater")),
        _ => Err(command_error(
            action,
            "requires exactly one of direction, spaceId, or index",
        )),
    }
}

fn destroy_space_target(
    action: HotkeyAction,
    space_id: Option<&str>,
    index: Option<usize>,
) -> Result<DestroySpaceTarget, HotkeyCommandError> {
    match (space_id, index) {
        (None, None) => Ok(DestroySpaceTarget::Current),
        (Some(space_id), None) => space_id
            .parse::<u64>()
            .map(|id| DestroySpaceTarget::SpaceId(SpaceId(id)))
            .map_err(|_| command_error(action, "spaceId must be an unsigned integer")),
        (None, Some(index)) if index > 0 => Ok(DestroySpaceTarget::Index(index)),
        (None, Some(_)) => Err(command_error(action, "index must be 1 or greater")),
        _ => Err(command_error(
            action,
            "requires only one of spaceId or index",
        )),
    }
}

fn move_space_target(
    action: HotkeyAction,
    direction: Option<&str>,
    index: Option<usize>,
) -> Result<MoveSpaceTarget, HotkeyCommandError> {
    match (direction, index) {
        (Some("prev"), None) => Ok(MoveSpaceTarget::Prev),
        (Some("next"), None) => Ok(MoveSpaceTarget::Next),
        (Some(_), None) => Err(command_error(action, "direction must be next or prev")),
        (None, Some(index)) if index > 0 => Ok(MoveSpaceTarget::Index(index)),
        (None, Some(_)) => Err(command_error(action, "index must be 1 or greater")),
        _ => Err(command_error(
            action,
            "requires exactly one of direction or index",
        )),
    }
}

fn display_target(
    action: HotkeyAction,
    direction: Option<&str>,
    display_id: Option<&str>,
) -> Result<DisplayTarget, HotkeyCommandError> {
    match (direction, display_id) {
        (Some(direction), None) => tree_direction(direction)
            .map(DisplayTarget::Direction)
            .ok_or_else(|| command_error(action, "direction must be left, right, up, or down")),
        (None, Some(display_id)) if !display_id.is_empty() => {
            Ok(DisplayTarget::Id(DisplayId(display_id.into())))
        }
        (None, Some(_)) => Err(command_error(action, "displayId must not be empty")),
        _ => Err(command_error(
            action,
            "requires exactly one of direction or displayId",
        )),
    }
}

fn tree_direction(value: &str) -> Option<FocusDirection> {
    FocusCommand::parse(value).and_then(FocusCommand::direction)
}

fn command_error(action: HotkeyAction, message: &str) -> HotkeyCommandError {
    HotkeyCommandError(format!("action '{}' {message}", action.as_str()))
}
