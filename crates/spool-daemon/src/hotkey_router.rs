//! Typed config commands become the same RPC requests used by CLI and App callers.

use spool_domain::{DisplayTarget, HotkeyCommand, KeyBinding, SpaceTarget};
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
        HotkeyCommand::ToggleFloating => (RPCMethod::ToggleFloating, None),
        HotkeyCommand::Quit => (RPCMethod::Quit, None),
        HotkeyCommand::Swap(direction) => (
            RPCMethod::Swap,
            Some(HashMap::from([(
                "direction".into(),
                direction.as_str().into(),
            )])),
        ),
        HotkeyCommand::SwapWindow(direction) => (
            RPCMethod::Swap,
            Some(HashMap::from([
                ("direction".into(), direction.as_str().into()),
                ("scope".into(), "window".into()),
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
    };
    let mut request = RPCRequest::with_method(id, method);
    request.params = params;
    request
}

fn space_target_params(target: SpaceTarget) -> HashMap<String, String> {
    match target {
        SpaceTarget::Step(step) => HashMap::from([("direction".into(), step.as_str().into())]),
        SpaceTarget::Id(space) => HashMap::from([("spaceId".into(), space.0.to_string())]),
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

    #[test]
    fn bundled_default_file_loads_28_bindings_and_routes_each_one() {
        let bindings = spool_config::parse_bindings(spool_config::bundled_default()).unwrap();
        let expected = [
            ("alt+r", spool_ipc::RPCMethod::Reconcile, None),
            (
                "alt+h",
                spool_ipc::RPCMethod::Focus,
                params(&[("direction", "left")]),
            ),
            (
                "alt+l",
                spool_ipc::RPCMethod::Focus,
                params(&[("direction", "right")]),
            ),
            (
                "alt+k",
                spool_ipc::RPCMethod::Focus,
                params(&[("direction", "up")]),
            ),
            (
                "alt+j",
                spool_ipc::RPCMethod::Focus,
                params(&[("direction", "down")]),
            ),
            (
                "alt+p",
                spool_ipc::RPCMethod::Focus,
                params(&[("direction", "parent")]),
            ),
            (
                "alt+c",
                spool_ipc::RPCMethod::Focus,
                params(&[("direction", "child")]),
            ),
            ("alt+t", spool_ipc::RPCMethod::Toggle, None),
            (
                "alt+f",
                spool_ipc::RPCMethod::Focus,
                params(&[("direction", "floating")]),
            ),
            (
                "alt+g",
                spool_ipc::RPCMethod::Focus,
                params(&[("direction", "tiling")]),
            ),
            ("alt+v", spool_ipc::RPCMethod::ToggleFloating, None),
            ("alt+q", spool_ipc::RPCMethod::Quit, None),
            (
                "alt+shift+h",
                spool_ipc::RPCMethod::Swap,
                params(&[("direction", "left"), ("scope", "window")]),
            ),
            (
                "alt+shift+l",
                spool_ipc::RPCMethod::Swap,
                params(&[("direction", "right"), ("scope", "window")]),
            ),
            (
                "alt+shift+k",
                spool_ipc::RPCMethod::Swap,
                params(&[("direction", "up"), ("scope", "window")]),
            ),
            (
                "alt+shift+j",
                spool_ipc::RPCMethod::Swap,
                params(&[("direction", "down"), ("scope", "window")]),
            ),
            (
                "alt+cmd+left",
                spool_ipc::RPCMethod::SwitchSpace,
                params(&[("direction", "prev")]),
            ),
            (
                "alt+cmd+right",
                spool_ipc::RPCMethod::SwitchSpace,
                params(&[("direction", "next")]),
            ),
            (
                "alt+cmd+shift+left",
                spool_ipc::RPCMethod::MoveContainerToSpace,
                params(&[("direction", "prev")]),
            ),
            (
                "alt+cmd+shift+right",
                spool_ipc::RPCMethod::MoveContainerToSpace,
                params(&[("direction", "next")]),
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
        ];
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
                HotkeyCommand::Focus(FocusCommand::Parent),
                spool_ipc::RPCMethod::Focus,
            ),
            (
                HotkeyCommand::Focus(FocusCommand::Child),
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
                HotkeyCommand::Focus(FocusCommand::Floating),
                spool_ipc::RPCMethod::Focus,
            ),
            (
                HotkeyCommand::Focus(FocusCommand::Tiling),
                spool_ipc::RPCMethod::Focus,
            ),
            (HotkeyCommand::ToggleTiling, spool_ipc::RPCMethod::Toggle),
            (
                HotkeyCommand::ToggleFloating,
                spool_ipc::RPCMethod::ToggleFloating,
            ),
            (HotkeyCommand::Quit, spool_ipc::RPCMethod::Quit),
        ] {
            let request = make_request(command);
            assert_eq!(request.typed_method(), Some(method));
        }
        for command in [
            FocusCommand::Left,
            FocusCommand::Right,
            FocusCommand::Up,
            FocusCommand::Down,
            FocusCommand::Parent,
            FocusCommand::Child,
            FocusCommand::Next,
            FocusCommand::Prev,
            FocusCommand::Floating,
            FocusCommand::Tiling,
        ] {
            assert_eq!(
                make_request(HotkeyCommand::Focus(command)).params,
                params(&[("direction", command.as_str())])
            );
        }
    }

    #[test]
    fn typed_targets_preserve_named_directions_ids_and_follow() {
        for (command, method, expected_params) in [
            (
                HotkeyCommand::Swap(FocusDirection::Left),
                spool_ipc::RPCMethod::Swap,
                params(&[("direction", "left")]),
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
