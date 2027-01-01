use slat_core::{HotkeyCommand, KeyBinding, LayoutRatioAction};
use slat_ipc::{RPCMethod, RPCRequest};
use slat_platform_api::legacy::{DestroySpaceTarget, DisplayTarget, MoveSpaceTarget, SpaceTarget};
use std::collections::HashMap;

pub(crate) fn request_for_binding(binding: KeyBinding, id: impl Into<String>) -> RPCRequest {
    let (method, params) = match binding.command {
        HotkeyCommand::Reconcile => (RPCMethod::Reconcile, None),
        HotkeyCommand::Focus(command) => (
            RPCMethod::Focus,
            Some(HashMap::from([(
                "direction".into(),
                command.as_str().into(),
            )])),
        ),
        HotkeyCommand::ToggleTiling => (RPCMethod::Toggle, None),
        HotkeyCommand::ToggleWindowLayer => (RPCMethod::ToggleFloating, None),
        HotkeyCommand::Quit => (RPCMethod::Quit, None),
        HotkeyCommand::Swap(direction) => (
            RPCMethod::Layout,
            Some(HashMap::from([
                (
                    "operation".into(),
                    crate::DIRECTIONAL_HOTKEY_OPERATION.into(),
                ),
                ("direction".into(), direction.as_str().into()),
            ])),
        ),
        HotkeyCommand::InsertFirst => (
            RPCMethod::Layout,
            Some(HashMap::from([
                ("operation".into(), "insert".into()),
                ("edge".into(), "first".into()),
            ])),
        ),
        HotkeyCommand::InsertLast => (
            RPCMethod::Layout,
            Some(HashMap::from([
                ("operation".into(), "insert".into()),
                ("edge".into(), "last".into()),
            ])),
        ),
        HotkeyCommand::SwitchSpace(target) => {
            (RPCMethod::SwitchSpace, Some(space_target_params(target)))
        }
        HotkeyCommand::MoveContainerToSpace { target, follow } => {
            let mut params = space_target_params(target);
            params.insert(
                "follow".into(),
                if follow { "true" } else { "false" }.into(),
            );
            (RPCMethod::MoveContainerToSpace, Some(params))
        }
        HotkeyCommand::CreateSpace => (RPCMethod::CreateSpace, None),
        HotkeyCommand::DestroySpace(target) => {
            (RPCMethod::DestroySpace, destroy_space_target_params(target))
        }
        HotkeyCommand::MoveSpace(target) => {
            (RPCMethod::MoveSpace, Some(move_space_target_params(target)))
        }
        HotkeyCommand::FocusDisplay(target) => {
            (RPCMethod::FocusDisplay, Some(display_target_params(target)))
        }
        HotkeyCommand::MoveContainerToDisplay { target, follow } => {
            let mut params = display_target_params(target);
            if follow {
                params.insert("follow".into(), "true".into());
            }
            (RPCMethod::MoveContainerToDisplay, Some(params))
        }
        HotkeyCommand::Maximize => (RPCMethod::Maximize, None),
        HotkeyCommand::EnterFullscreen => (RPCMethod::EnterFullscreen, None),
        HotkeyCommand::ExitFullscreen => (RPCMethod::ExitFullscreen, None),
        HotkeyCommand::ToggleFullscreen => (RPCMethod::ToggleFullscreen, None),
        HotkeyCommand::CloseWindow => (RPCMethod::CloseWindow, None),
        HotkeyCommand::QuitApp => (RPCMethod::QuitApp, None),
        HotkeyCommand::LayoutRatio(action) => (
            RPCMethod::Layout,
            Some(HashMap::from([(
                "operation".into(),
                ratio_operation(action).into(),
            )])),
        ),
    };
    let mut request = RPCRequest::with_method(id, method);
    request.params = params;
    request
}

fn ratio_operation(action: LayoutRatioAction) -> &'static str {
    match action {
        LayoutRatioAction::Cycle => crate::RATIO_CYCLE_OPERATION,
        LayoutRatioAction::Grow => crate::RATIO_GROW_OPERATION,
        LayoutRatioAction::Shrink => crate::RATIO_SHRINK_OPERATION,
    }
}

fn space_target_params(target: SpaceTarget) -> HashMap<String, String> {
    match target {
        SpaceTarget::Step(step) => HashMap::from([("direction".into(), step.as_str().into())]),
        SpaceTarget::StepWrap(step) => HashMap::from([
            ("direction".into(), step.as_str().into()),
            ("wrap".into(), "true".into()),
        ]),
        SpaceTarget::Id(space) => HashMap::from([("spaceId".into(), space.0.to_string())]),
        SpaceTarget::Index(index) => HashMap::from([("index".into(), index.to_string())]),
    }
}

fn destroy_space_target_params(target: DestroySpaceTarget) -> Option<HashMap<String, String>> {
    match target {
        DestroySpaceTarget::Current => None,
        DestroySpaceTarget::SpaceId(space) => {
            Some(HashMap::from([("spaceId".into(), space.0.to_string())]))
        }
        DestroySpaceTarget::Index(index) => {
            Some(HashMap::from([("index".into(), index.to_string())]))
        }
    }
}

fn move_space_target_params(target: MoveSpaceTarget) -> HashMap<String, String> {
    match target {
        MoveSpaceTarget::Prev => HashMap::from([("direction".into(), "prev".into())]),
        MoveSpaceTarget::Next => HashMap::from([("direction".into(), "next".into())]),
        MoveSpaceTarget::Index(index) => HashMap::from([("index".into(), index.to_string())]),
    }
}

fn display_target_params(target: DisplayTarget) -> HashMap<String, String> {
    match target {
        DisplayTarget::Direction(direction) => {
            HashMap::from([("direction".into(), direction.as_str().into())])
        }
        DisplayTarget::Id(display) => HashMap::from([("displayId".into(), display.0)]),
    }
}
