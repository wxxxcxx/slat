//! Config actions become the same RPC requests used by CLI and App callers.

use spool_domain::HotkeyAction;
use spool_ipc::RPCRequest;
use std::collections::HashMap;

pub(crate) fn request_for_action(action: HotkeyAction, id: impl Into<String>) -> RPCRequest {
    let (method, direction) = match action {
        HotkeyAction::Reconcile => ("reconcile", None),
        HotkeyAction::FocusLeft => ("focus", Some("left")),
        HotkeyAction::FocusRight => ("focus", Some("right")),
        HotkeyAction::FocusUp => ("focus", Some("up")),
        HotkeyAction::FocusDown => ("focus", Some("down")),
        HotkeyAction::FocusParent => ("focus", Some("parent")),
        HotkeyAction::FocusChild => ("focus", Some("child")),
        HotkeyAction::ToggleTiling => ("toggle", None),
        HotkeyAction::FocusFloating => ("focus", Some("floating")),
        HotkeyAction::FocusTiling => ("focus", Some("tiling")),
        HotkeyAction::ToggleFloating => ("toggleFloating", None),
        HotkeyAction::Quit => ("quit", None),
    };
    let params = direction
        .map(|direction| HashMap::from([("direction".to_string(), direction.to_string())]));
    RPCRequest {
        id: id.into(),
        method: method.to_string(),
        params,
    }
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
