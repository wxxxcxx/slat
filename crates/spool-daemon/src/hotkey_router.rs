//! Config actions become the same RPC requests used by CLI and App callers.

use spool_domain::HotkeyAction;
use spool_ipc::{RPCMethod, RPCRequest};
use std::collections::HashMap;

pub(crate) fn request_for_action(action: HotkeyAction, id: impl Into<String>) -> RPCRequest {
    let (method, direction) = match action {
        HotkeyAction::Reconcile => (RPCMethod::Reconcile, None),
        HotkeyAction::FocusLeft => (RPCMethod::Focus, Some("left")),
        HotkeyAction::FocusRight => (RPCMethod::Focus, Some("right")),
        HotkeyAction::FocusUp => (RPCMethod::Focus, Some("up")),
        HotkeyAction::FocusDown => (RPCMethod::Focus, Some("down")),
        HotkeyAction::FocusParent => (RPCMethod::Focus, Some("parent")),
        HotkeyAction::FocusChild => (RPCMethod::Focus, Some("child")),
        HotkeyAction::ToggleTiling => (RPCMethod::Toggle, None),
        HotkeyAction::FocusFloating => (RPCMethod::Focus, Some("floating")),
        HotkeyAction::FocusTiling => (RPCMethod::Focus, Some("tiling")),
        HotkeyAction::ToggleFloating => (RPCMethod::ToggleFloating, None),
        HotkeyAction::Quit => (RPCMethod::Quit, None),
    };
    let params = direction
        .map(|direction| HashMap::from([("direction".to_string(), direction.to_string())]));
    let mut request = RPCRequest::with_method(id, method);
    request.params = params;
    request
}

#[cfg(test)]
mod tests {
    use super::request_for_action;
    use spool_domain::{HotkeyAction, KeyBindingTable, KeyChord, KeyModifiers};

    #[test]
    fn lua_configuration_reaches_the_canonical_command_request() {
        let bindings = spool_config::parse_bindings(
            r#"keys = { { chord = "ctrl+alt+grave", action = "toggleTiling" } }"#,
        )
        .unwrap();
        let table = KeyBindingTable::new(bindings);
        let chord = KeyChord::parse("ctrl+alt+grave").unwrap();
        let action = table
            .action(KeyModifiers::CONTROL | KeyModifiers::OPTION, chord.key_code)
            .expect("configured chord resolves to an action");

        let request = request_for_action(action, "hotkey-1");

        assert_eq!(request.id, "hotkey-1");
        assert_eq!(request.method, "toggle");
        assert_eq!(request.params, None);
    }

    #[test]
    fn every_action_uses_the_existing_rpc_vocabulary() {
        for action in HotkeyAction::ALL {
            let request = request_for_action(action, "hotkey");
            match action {
                HotkeyAction::Reconcile => assert_eq!(request.method, "reconcile"),
                HotkeyAction::FocusLeft => {
                    assert_eq!(request.method, "focus");
                    assert_eq!(request.params.unwrap().get("direction").unwrap(), "left");
                }
                HotkeyAction::FocusRight => assert_eq!(request.method, "focus"),
                HotkeyAction::FocusUp => assert_eq!(request.method, "focus"),
                HotkeyAction::FocusDown => assert_eq!(request.method, "focus"),
                HotkeyAction::FocusParent => assert_eq!(request.method, "focus"),
                HotkeyAction::FocusChild => assert_eq!(request.method, "focus"),
                HotkeyAction::ToggleTiling => assert_eq!(request.method, "toggle"),
                HotkeyAction::FocusFloating => assert_eq!(request.method, "focus"),
                HotkeyAction::FocusTiling => assert_eq!(request.method, "focus"),
                HotkeyAction::ToggleFloating => assert_eq!(request.method, "toggleFloating"),
                HotkeyAction::Quit => assert_eq!(request.method, "quit"),
            }
        }
    }
}
