//! Config actions become the same RPC requests used by CLI and App callers.

use spool_domain::{HotkeyAction, KeyBinding};
use spool_ipc::{RPCMethod, RPCRequest};
use std::collections::HashMap;

pub(crate) fn request_for_binding(binding: KeyBinding, id: impl Into<String>) -> RPCRequest {
    let action = binding.action;
    let method = match action {
        HotkeyAction::Reconcile => RPCMethod::Reconcile,
        HotkeyAction::FocusLeft
        | HotkeyAction::FocusRight
        | HotkeyAction::FocusUp
        | HotkeyAction::FocusDown
        | HotkeyAction::FocusParent
        | HotkeyAction::FocusChild
        | HotkeyAction::FocusFloating
        | HotkeyAction::FocusTiling => RPCMethod::Focus,
        HotkeyAction::ToggleTiling => RPCMethod::Toggle,
        HotkeyAction::ToggleFloating => RPCMethod::ToggleFloating,
        HotkeyAction::Quit => RPCMethod::Quit,
        HotkeyAction::Swap => RPCMethod::Swap,
        HotkeyAction::SwitchSpace => RPCMethod::SwitchSpace,
        HotkeyAction::MoveContainerToSpace => RPCMethod::MoveContainerToSpace,
        HotkeyAction::FocusDisplay => RPCMethod::FocusDisplay,
        HotkeyAction::MoveContainerToDisplay => RPCMethod::MoveContainerToDisplay,
    };
    let mut params = HashMap::new();
    match action {
        HotkeyAction::FocusLeft => {
            params.insert("direction".into(), "left".into());
        }
        HotkeyAction::FocusRight => {
            params.insert("direction".into(), "right".into());
        }
        HotkeyAction::FocusUp => {
            params.insert("direction".into(), "up".into());
        }
        HotkeyAction::FocusDown => {
            params.insert("direction".into(), "down".into());
        }
        HotkeyAction::FocusParent => {
            params.insert("direction".into(), "parent".into());
        }
        HotkeyAction::FocusChild => {
            params.insert("direction".into(), "child".into());
        }
        HotkeyAction::FocusFloating => {
            params.insert("direction".into(), "floating".into());
        }
        HotkeyAction::FocusTiling => {
            params.insert("direction".into(), "tiling".into());
        }
        HotkeyAction::Swap
        | HotkeyAction::SwitchSpace
        | HotkeyAction::MoveContainerToSpace
        | HotkeyAction::FocusDisplay
        | HotkeyAction::MoveContainerToDisplay => {
            if let Some(direction) = binding.direction {
                params.insert("direction".into(), direction);
            }
            if let Some(space_id) = binding.space_id {
                params.insert("spaceId".into(), space_id);
            }
            if let Some(display_id) = binding.display_id {
                params.insert("displayId".into(), display_id);
            }
            if binding.follow {
                params.insert("follow".into(), "true".into());
            }
        }
        HotkeyAction::Reconcile
        | HotkeyAction::ToggleTiling
        | HotkeyAction::ToggleFloating
        | HotkeyAction::Quit => {}
    }
    let mut request = RPCRequest::with_method(id, method);
    request.params = (!params.is_empty()).then_some(params);
    request
}

#[cfg(test)]
mod tests {
    use super::request_for_binding;
    use spool_domain::{HotkeyAction, KeyBindingTable, KeyChord};

    fn binding(source: &str) -> spool_domain::KeyBinding {
        let bindings = spool_config::parse_bindings(source).unwrap();
        KeyBindingTable::new(bindings)
            .bindings()
            .first()
            .unwrap()
            .clone()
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

    #[test]
    fn every_simple_action_uses_the_existing_rpc_vocabulary() {
        for action in [
            HotkeyAction::Reconcile,
            HotkeyAction::FocusLeft,
            HotkeyAction::FocusRight,
            HotkeyAction::FocusUp,
            HotkeyAction::FocusDown,
            HotkeyAction::FocusParent,
            HotkeyAction::FocusChild,
            HotkeyAction::ToggleTiling,
            HotkeyAction::FocusFloating,
            HotkeyAction::FocusTiling,
            HotkeyAction::ToggleFloating,
            HotkeyAction::Quit,
        ] {
            let request = request_for_binding(
                spool_domain::KeyBinding {
                    chord: KeyChord::parse("ctrl+alt+grave").unwrap(),
                    action,
                    direction: None,
                    space_id: None,
                    display_id: None,
                    follow: false,
                },
                "hotkey",
            );
            let expected = match action {
                HotkeyAction::Reconcile => "reconcile",
                HotkeyAction::ToggleTiling => "toggle",
                HotkeyAction::ToggleFloating => "toggleFloating",
                HotkeyAction::Quit => "quit",
                _ => "focus",
            };
            assert_eq!(request.method, expected);
        }
    }

    #[test]
    fn parameterized_actions_preserve_named_targets_and_follow() {
        let request = request_for_binding(
            binding(
                r#"keys = { { chord = "alt+shift+2", action = "moveContainerToSpace", spaceId = "368", follow = true } }"#,
            ),
            "hotkey",
        );
        assert_eq!(request.method, "moveContainerToSpace");
        let params = request.params.unwrap();
        assert_eq!(params.get("spaceId").map(String::as_str), Some("368"));
        assert_eq!(params.get("direction"), None);
        assert_eq!(params.get("follow").map(String::as_str), Some("true"));

        let request = request_for_binding(
            binding(
                r#"keys = { { chord = "ctrl+alt+shift+l", action = "moveContainerToDisplay", direction = "right" } }"#,
            ),
            "hotkey",
        );
        assert_eq!(request.method, "moveContainerToDisplay");
        assert_eq!(
            request.params.unwrap().get("direction").map(String::as_str),
            Some("right")
        );
    }
}
