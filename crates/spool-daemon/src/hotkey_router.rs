//! Typed config commands become the same RPC requests used by CLI and App callers.

use spool_domain::{DisplayTarget, HotkeyCommand, KeyBinding, LayoutRatioAction, SpaceTarget};
use spool_ipc::{RPCMethod, RPCRequest};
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
            if follow {
                params.insert("follow".into(), "true".into());
            }
            (RPCMethod::MoveContainerToSpace, Some(params))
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
        SpaceTarget::Id(space) => HashMap::from([("spaceId".into(), space.0.to_string())]),
        SpaceTarget::Index(index) => HashMap::from([("index".into(), index.to_string())]),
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

#[cfg(test)]
mod tests {
    use super::request_for_binding;
    use spool_domain::{
        DisplayId, DisplayTarget, FocusCommand, FocusDirection, HotkeyCommand, KeyBindingTable,
        KeyChord, SpaceId, SpaceStep, SpaceTarget,
    };
    use std::collections::HashMap;

    fn binding(source: &str) -> spool_domain::KeyBinding {
        let bindings = spool_config::parse_bindings(source).unwrap();
        KeyBindingTable::new(bindings)
            .bindings()
            .first()
            .unwrap()
            .clone()
    }

    fn make_request(command: HotkeyCommand) -> spool_ipc::RPCRequest {
        request_for_binding(
            spool_domain::KeyBinding {
                chord: KeyChord::parse("ctrl+alt+grave").unwrap(),
                command,
            },
            "hotkey",
        )
    }

    #[test]
    fn lua_configuration_reaches_the_canonical_command_request() {
        let binding =
            binding(r#"keys = { { chord = "ctrl+alt+grave", action = "toggleTiling" } }"#);
        let chord = KeyChord::parse("ctrl+alt+grave").unwrap();
        assert_eq!(binding.chord, chord);

        let request = request_for_binding(binding, "hotkey-1");

        assert_eq!(request.id, "hotkey-1");
        assert_eq!(request.method, "toggle");
        assert_eq!(request.params, None);
    }

    fn params(pairs: &[(&str, &str)]) -> Option<HashMap<String, String>> {
        Some(
            pairs
                .iter()
                .map(|(key, value)| ((*key).into(), (*value).into()))
                .collect(),
        )
    }

    fn assert_request(
        command: HotkeyCommand,
        method: spool_ipc::RPCMethod,
        expected_params: Option<HashMap<String, String>>,
    ) {
        let request = make_request(command);
        assert_eq!(request.typed_method(), Some(method));
        assert_eq!(request.params, expected_params);
    }

    fn directional_hotkey_params(direction: &str) -> Option<HashMap<String, String>> {
        params(&[
            ("operation", crate::DIRECTIONAL_HOTKEY_OPERATION),
            ("direction", direction),
        ])
    }

    fn layout_insert_params(edge: &str) -> Option<HashMap<String, String>> {
        params(&[("operation", "insert"), ("edge", edge)])
    }

    fn focus_params(direction: &str) -> Option<HashMap<String, String>> {
        params(&[("direction", direction)])
    }

    #[test]
    fn bundled_default_file_loads_expected_bindings_and_routes_each_one() {
        let bindings = spool_config::parse_bindings(spool_config::bundled_default()).unwrap();
        let expected = [
            ("alt+r", spool_ipc::RPCMethod::Reconcile, None),
            ("alt+h", spool_ipc::RPCMethod::Focus, focus_params("left")),
            ("alt+l", spool_ipc::RPCMethod::Focus, focus_params("right")),
            ("alt+k", spool_ipc::RPCMethod::Focus, focus_params("up")),
            ("alt+j", spool_ipc::RPCMethod::Focus, focus_params("down")),
            (
                "alt+home",
                spool_ipc::RPCMethod::Focus,
                focus_params("first"),
            ),
            ("alt+end", spool_ipc::RPCMethod::Focus, focus_params("last")),
            ("alt+f", spool_ipc::RPCMethod::ToggleFloating, None),
            (
                "alt+g",
                spool_ipc::RPCMethod::Focus,
                focus_params("toggleLayer"),
            ),
            ("alt+enter", spool_ipc::RPCMethod::Maximize, None),
            (
                "alt+0",
                spool_ipc::RPCMethod::Layout,
                params(&[("operation", "ratioCycle")]),
            ),
            (
                "alt+equal",
                spool_ipc::RPCMethod::Layout,
                params(&[("operation", "ratioGrow")]),
            ),
            (
                "alt+minus",
                spool_ipc::RPCMethod::Layout,
                params(&[("operation", "ratioShrink")]),
            ),
            (
                "alt+shift+h",
                spool_ipc::RPCMethod::Layout,
                directional_hotkey_params("left"),
            ),
            (
                "alt+shift+l",
                spool_ipc::RPCMethod::Layout,
                directional_hotkey_params("right"),
            ),
            (
                "alt+shift+k",
                spool_ipc::RPCMethod::Layout,
                directional_hotkey_params("up"),
            ),
            (
                "alt+shift+j",
                spool_ipc::RPCMethod::Layout,
                directional_hotkey_params("down"),
            ),
            (
                "alt+shift+home",
                spool_ipc::RPCMethod::Layout,
                layout_insert_params("first"),
            ),
            (
                "alt+shift+end",
                spool_ipc::RPCMethod::Layout,
                layout_insert_params("last"),
            ),
            (
                "alt+[",
                spool_ipc::RPCMethod::SwitchSpace,
                params(&[("direction", "prev")]),
            ),
            (
                "alt+]",
                spool_ipc::RPCMethod::SwitchSpace,
                params(&[("direction", "next")]),
            ),
            (
                "alt+shift+[",
                spool_ipc::RPCMethod::MoveContainerToSpace,
                params(&[("direction", "prev")]),
            ),
            (
                "alt+shift+]",
                spool_ipc::RPCMethod::MoveContainerToSpace,
                params(&[("direction", "next")]),
            ),
            (
                "alt+1",
                spool_ipc::RPCMethod::SwitchSpace,
                params(&[("index", "1")]),
            ),
            (
                "alt+2",
                spool_ipc::RPCMethod::SwitchSpace,
                params(&[("index", "2")]),
            ),
            (
                "alt+3",
                spool_ipc::RPCMethod::SwitchSpace,
                params(&[("index", "3")]),
            ),
            (
                "alt+4",
                spool_ipc::RPCMethod::SwitchSpace,
                params(&[("index", "4")]),
            ),
            (
                "alt+5",
                spool_ipc::RPCMethod::SwitchSpace,
                params(&[("index", "5")]),
            ),
            (
                "alt+6",
                spool_ipc::RPCMethod::SwitchSpace,
                params(&[("index", "6")]),
            ),
            (
                "alt+7",
                spool_ipc::RPCMethod::SwitchSpace,
                params(&[("index", "7")]),
            ),
            (
                "alt+8",
                spool_ipc::RPCMethod::SwitchSpace,
                params(&[("index", "8")]),
            ),
            (
                "alt+9",
                spool_ipc::RPCMethod::SwitchSpace,
                params(&[("index", "9")]),
            ),
            (
                "alt+shift+1",
                spool_ipc::RPCMethod::MoveContainerToSpace,
                params(&[("index", "1")]),
            ),
            (
                "alt+shift+2",
                spool_ipc::RPCMethod::MoveContainerToSpace,
                params(&[("index", "2")]),
            ),
            (
                "alt+shift+3",
                spool_ipc::RPCMethod::MoveContainerToSpace,
                params(&[("index", "3")]),
            ),
            (
                "alt+shift+4",
                spool_ipc::RPCMethod::MoveContainerToSpace,
                params(&[("index", "4")]),
            ),
            (
                "alt+shift+5",
                spool_ipc::RPCMethod::MoveContainerToSpace,
                params(&[("index", "5")]),
            ),
            (
                "alt+shift+6",
                spool_ipc::RPCMethod::MoveContainerToSpace,
                params(&[("index", "6")]),
            ),
            (
                "alt+shift+7",
                spool_ipc::RPCMethod::MoveContainerToSpace,
                params(&[("index", "7")]),
            ),
            (
                "alt+shift+8",
                spool_ipc::RPCMethod::MoveContainerToSpace,
                params(&[("index", "8")]),
            ),
            (
                "alt+shift+9",
                spool_ipc::RPCMethod::MoveContainerToSpace,
                params(&[("index", "9")]),
            ),
            (
                "ctrl+alt+h",
                spool_ipc::RPCMethod::FocusDisplay,
                params(&[("direction", "left")]),
            ),
            (
                "ctrl+alt+l",
                spool_ipc::RPCMethod::FocusDisplay,
                params(&[("direction", "right")]),
            ),
            (
                "ctrl+alt+k",
                spool_ipc::RPCMethod::FocusDisplay,
                params(&[("direction", "up")]),
            ),
            (
                "ctrl+alt+j",
                spool_ipc::RPCMethod::FocusDisplay,
                params(&[("direction", "down")]),
            ),
            (
                "ctrl+alt+shift+h",
                spool_ipc::RPCMethod::MoveContainerToDisplay,
                params(&[("direction", "left")]),
            ),
            (
                "ctrl+alt+shift+l",
                spool_ipc::RPCMethod::MoveContainerToDisplay,
                params(&[("direction", "right")]),
            ),
            (
                "ctrl+alt+shift+k",
                spool_ipc::RPCMethod::MoveContainerToDisplay,
                params(&[("direction", "up")]),
            ),
            (
                "ctrl+alt+shift+j",
                spool_ipc::RPCMethod::MoveContainerToDisplay,
                params(&[("direction", "down")]),
            ),
            ("ctrl+alt+shift+cmd+q", spool_ipc::RPCMethod::Quit, None),
        ];
        assert_eq!(bindings.len(), 50);
        assert_eq!(bindings.len(), expected.len());
        for (binding, (chord, method, expected_params)) in bindings.into_iter().zip(expected) {
            assert_eq!(binding.chord, KeyChord::parse(chord).unwrap());
            let request = request_for_binding(binding, "default-hotkey");
            assert_eq!(request.typed_method(), Some(method), "chord {chord}");
            assert_eq!(request.params, expected_params, "chord {chord}");
        }
    }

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
                params(&[("direction", "next")]),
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
}
