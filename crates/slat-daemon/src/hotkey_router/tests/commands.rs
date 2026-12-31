use super::support::{
    assert_request, directional_hotkey_params, layout_insert_params, make_request, params,
};
use slat_platform_api::legacy::{
    DestroySpaceTarget, DisplayId, DisplayTarget, FocusCommand, FocusDirection, HotkeyCommand,
    MoveSpaceTarget, SpaceId, SpaceStep, SpaceTarget,
};

#[test]
fn typed_simple_commands_route_to_the_existing_rpc_vocabulary() {
    for (command, method) in [
        (HotkeyCommand::Reconcile, slat_ipc::RPCMethod::Reconcile),
        (
            HotkeyCommand::Focus(FocusCommand::Left),
            slat_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::Right),
            slat_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::Up),
            slat_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::Down),
            slat_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::Next),
            slat_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::Prev),
            slat_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::First),
            slat_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::Last),
            slat_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::Floating),
            slat_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::Tiling),
            slat_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::ToggleLayer),
            slat_ipc::RPCMethod::Focus,
        ),
        (HotkeyCommand::Maximize, slat_ipc::RPCMethod::Maximize),
        (HotkeyCommand::ToggleTiling, slat_ipc::RPCMethod::Toggle),
        (
            HotkeyCommand::ToggleWindowLayer,
            slat_ipc::RPCMethod::ToggleFloating,
        ),
        (HotkeyCommand::Quit, slat_ipc::RPCMethod::Quit),
        (HotkeyCommand::InsertFirst, slat_ipc::RPCMethod::Layout),
        (HotkeyCommand::InsertLast, slat_ipc::RPCMethod::Layout),
        (
            HotkeyCommand::LayoutRatio(slat_platform_api::legacy::LayoutRatioAction::Cycle),
            slat_ipc::RPCMethod::Layout,
        ),
        (
            HotkeyCommand::LayoutRatio(slat_platform_api::legacy::LayoutRatioAction::Grow),
            slat_ipc::RPCMethod::Layout,
        ),
        (
            HotkeyCommand::LayoutRatio(slat_platform_api::legacy::LayoutRatioAction::Shrink),
            slat_ipc::RPCMethod::Layout,
        ),
    ] {
        let request = make_request(command);
        assert_eq!(request.typed_method(), Some(method));
    }
    for command in [
        FocusCommand::Left,
        FocusCommand::Right,
        FocusCommand::Up,
        FocusCommand::Down,
        FocusCommand::Next,
        FocusCommand::Prev,
        FocusCommand::First,
        FocusCommand::Last,
        FocusCommand::Floating,
        FocusCommand::Tiling,
        FocusCommand::ToggleLayer,
    ] {
        assert_eq!(
            make_request(HotkeyCommand::Focus(command)).params,
            params(&[("direction", command.as_str())])
        );
    }
}

#[test]
fn ratio_actions_route_to_their_layout_operations() {
    for (action, operation) in [
        (
            slat_platform_api::legacy::LayoutRatioAction::Cycle,
            "ratioCycle",
        ),
        (
            slat_platform_api::legacy::LayoutRatioAction::Grow,
            "ratioGrow",
        ),
        (
            slat_platform_api::legacy::LayoutRatioAction::Shrink,
            "ratioShrink",
        ),
    ] {
        assert_request(
            HotkeyCommand::LayoutRatio(action),
            slat_ipc::RPCMethod::Layout,
            params(&[("operation", operation)]),
        );
    }
}

#[test]
fn typed_targets_preserve_named_directions_ids_and_follow() {
    for (command, method, expected_params) in [
        (
            HotkeyCommand::Swap(FocusDirection::Left),
            slat_ipc::RPCMethod::Layout,
            directional_hotkey_params("left"),
        ),
        (
            HotkeyCommand::InsertFirst,
            slat_ipc::RPCMethod::Layout,
            layout_insert_params("first"),
        ),
        (
            HotkeyCommand::InsertLast,
            slat_ipc::RPCMethod::Layout,
            layout_insert_params("last"),
        ),
        (
            HotkeyCommand::SwitchSpace(SpaceTarget::Step(SpaceStep::Prev)),
            slat_ipc::RPCMethod::SwitchSpace,
            params(&[("direction", "prev")]),
        ),
        (
            HotkeyCommand::SwitchSpace(SpaceTarget::Id(SpaceId(368))),
            slat_ipc::RPCMethod::SwitchSpace,
            params(&[("spaceId", "368")]),
        ),
        (
            HotkeyCommand::MoveContainerToSpace {
                target: SpaceTarget::Step(SpaceStep::Next),
                follow: false,
            },
            slat_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("direction", "next"), ("follow", "false")]),
        ),
        (
            HotkeyCommand::MoveContainerToSpace {
                target: SpaceTarget::Id(SpaceId(368)),
                follow: true,
            },
            slat_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("spaceId", "368"), ("follow", "true")]),
        ),
        (
            HotkeyCommand::FocusDisplay(DisplayTarget::Direction(FocusDirection::Right)),
            slat_ipc::RPCMethod::FocusDisplay,
            params(&[("direction", "right")]),
        ),
        (
            HotkeyCommand::FocusDisplay(DisplayTarget::Id(DisplayId("display-uuid".into()))),
            slat_ipc::RPCMethod::FocusDisplay,
            params(&[("displayId", "display-uuid")]),
        ),
        (
            HotkeyCommand::MoveContainerToDisplay {
                target: DisplayTarget::Direction(FocusDirection::Up),
                follow: false,
            },
            slat_ipc::RPCMethod::MoveContainerToDisplay,
            params(&[("direction", "up")]),
        ),
        (
            HotkeyCommand::MoveContainerToDisplay {
                target: DisplayTarget::Id(DisplayId("display-uuid".into())),
                follow: true,
            },
            slat_ipc::RPCMethod::MoveContainerToDisplay,
            params(&[("displayId", "display-uuid"), ("follow", "true")]),
        ),
    ] {
        assert_request(command, method, expected_params);
    }
}

#[test]
fn space_lifecycle_commands_route_to_their_rpc_methods() {
    for (command, method, expected_params) in [
        (
            HotkeyCommand::CreateSpace,
            slat_ipc::RPCMethod::CreateSpace,
            None,
        ),
        (
            HotkeyCommand::DestroySpace(DestroySpaceTarget::Current),
            slat_ipc::RPCMethod::DestroySpace,
            None,
        ),
        (
            HotkeyCommand::DestroySpace(DestroySpaceTarget::SpaceId(SpaceId(368))),
            slat_ipc::RPCMethod::DestroySpace,
            params(&[("spaceId", "368")]),
        ),
        (
            HotkeyCommand::DestroySpace(DestroySpaceTarget::Index(2)),
            slat_ipc::RPCMethod::DestroySpace,
            params(&[("index", "2")]),
        ),
        (
            HotkeyCommand::MoveSpace(MoveSpaceTarget::Prev),
            slat_ipc::RPCMethod::MoveSpace,
            params(&[("direction", "prev")]),
        ),
        (
            HotkeyCommand::MoveSpace(MoveSpaceTarget::Next),
            slat_ipc::RPCMethod::MoveSpace,
            params(&[("direction", "next")]),
        ),
        (
            HotkeyCommand::MoveSpace(MoveSpaceTarget::Index(4)),
            slat_ipc::RPCMethod::MoveSpace,
            params(&[("index", "4")]),
        ),
    ] {
        assert_request(command, method, expected_params);
    }
}
