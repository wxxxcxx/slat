use super::support::{
    assert_request, directional_hotkey_params, layout_insert_params, make_request, params,
};
use spool_domain::{
    DestroySpaceTarget, DisplayId, DisplayTarget, FocusCommand, FocusDirection, HotkeyCommand,
    MoveSpaceTarget, SpaceId, SpaceStep, SpaceTarget,
};

#[test]
fn typed_simple_commands_route_to_the_existing_rpc_vocabulary() {
    for (command, method) in [
        (HotkeyCommand::Reconcile, spool_ipc::RPCMethod::Reconcile),
        (
            HotkeyCommand::Focus(FocusCommand::Left),
            spool_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::Right),
            spool_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::Up),
            spool_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::Down),
            spool_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::Next),
            spool_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::Prev),
            spool_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::First),
            spool_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::Last),
            spool_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::Floating),
            spool_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::Tiling),
            spool_ipc::RPCMethod::Focus,
        ),
        (
            HotkeyCommand::Focus(FocusCommand::ToggleLayer),
            spool_ipc::RPCMethod::Focus,
        ),
        (HotkeyCommand::Maximize, spool_ipc::RPCMethod::Maximize),
        (HotkeyCommand::ToggleTiling, spool_ipc::RPCMethod::Toggle),
        (
            HotkeyCommand::ToggleWindowLayer,
            spool_ipc::RPCMethod::ToggleFloating,
        ),
        (HotkeyCommand::Quit, spool_ipc::RPCMethod::Quit),
        (HotkeyCommand::InsertFirst, spool_ipc::RPCMethod::Layout),
        (HotkeyCommand::InsertLast, spool_ipc::RPCMethod::Layout),
        (
            HotkeyCommand::LayoutRatio(spool_domain::LayoutRatioAction::Cycle),
            spool_ipc::RPCMethod::Layout,
        ),
        (
            HotkeyCommand::LayoutRatio(spool_domain::LayoutRatioAction::Grow),
            spool_ipc::RPCMethod::Layout,
        ),
        (
            HotkeyCommand::LayoutRatio(spool_domain::LayoutRatioAction::Shrink),
            spool_ipc::RPCMethod::Layout,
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
        (spool_domain::LayoutRatioAction::Cycle, "ratioCycle"),
        (spool_domain::LayoutRatioAction::Grow, "ratioGrow"),
        (spool_domain::LayoutRatioAction::Shrink, "ratioShrink"),
    ] {
        assert_request(
            HotkeyCommand::LayoutRatio(action),
            spool_ipc::RPCMethod::Layout,
            params(&[("operation", operation)]),
        );
    }
}

#[test]
fn typed_targets_preserve_named_directions_ids_and_follow() {
    for (command, method, expected_params) in [
        (
            HotkeyCommand::Swap(FocusDirection::Left),
            spool_ipc::RPCMethod::Layout,
            directional_hotkey_params("left"),
        ),
        (
            HotkeyCommand::InsertFirst,
            spool_ipc::RPCMethod::Layout,
            layout_insert_params("first"),
        ),
        (
            HotkeyCommand::InsertLast,
            spool_ipc::RPCMethod::Layout,
            layout_insert_params("last"),
        ),
        (
            HotkeyCommand::SwitchSpace(SpaceTarget::Step(SpaceStep::Prev)),
            spool_ipc::RPCMethod::SwitchSpace,
            params(&[("direction", "prev")]),
        ),
        (
            HotkeyCommand::SwitchSpace(SpaceTarget::Id(SpaceId(368))),
            spool_ipc::RPCMethod::SwitchSpace,
            params(&[("spaceId", "368")]),
        ),
        (
            HotkeyCommand::MoveContainerToSpace {
                target: SpaceTarget::Step(SpaceStep::Next),
                follow: false,
            },
            spool_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("direction", "next"), ("follow", "false")]),
        ),
        (
            HotkeyCommand::MoveContainerToSpace {
                target: SpaceTarget::Id(SpaceId(368)),
                follow: true,
            },
            spool_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("spaceId", "368"), ("follow", "true")]),
        ),
        (
            HotkeyCommand::FocusDisplay(DisplayTarget::Direction(FocusDirection::Right)),
            spool_ipc::RPCMethod::FocusDisplay,
            params(&[("direction", "right")]),
        ),
        (
            HotkeyCommand::FocusDisplay(DisplayTarget::Id(DisplayId("display-uuid".into()))),
            spool_ipc::RPCMethod::FocusDisplay,
            params(&[("displayId", "display-uuid")]),
        ),
        (
            HotkeyCommand::MoveContainerToDisplay {
                target: DisplayTarget::Direction(FocusDirection::Up),
                follow: false,
            },
            spool_ipc::RPCMethod::MoveContainerToDisplay,
            params(&[("direction", "up")]),
        ),
        (
            HotkeyCommand::MoveContainerToDisplay {
                target: DisplayTarget::Id(DisplayId("display-uuid".into())),
                follow: true,
            },
            spool_ipc::RPCMethod::MoveContainerToDisplay,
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
            spool_ipc::RPCMethod::CreateSpace,
            None,
        ),
        (
            HotkeyCommand::DestroySpace(DestroySpaceTarget::Current),
            spool_ipc::RPCMethod::DestroySpace,
            None,
        ),
        (
            HotkeyCommand::DestroySpace(DestroySpaceTarget::SpaceId(SpaceId(368))),
            spool_ipc::RPCMethod::DestroySpace,
            params(&[("spaceId", "368")]),
        ),
        (
            HotkeyCommand::DestroySpace(DestroySpaceTarget::Index(2)),
            spool_ipc::RPCMethod::DestroySpace,
            params(&[("index", "2")]),
        ),
        (
            HotkeyCommand::MoveSpace(MoveSpaceTarget::Prev),
            spool_ipc::RPCMethod::MoveSpace,
            params(&[("direction", "prev")]),
        ),
        (
            HotkeyCommand::MoveSpace(MoveSpaceTarget::Next),
            spool_ipc::RPCMethod::MoveSpace,
            params(&[("direction", "next")]),
        ),
        (
            HotkeyCommand::MoveSpace(MoveSpaceTarget::Index(4)),
            spool_ipc::RPCMethod::MoveSpace,
            params(&[("index", "4")]),
        ),
    ] {
        assert_request(command, method, expected_params);
    }
}
