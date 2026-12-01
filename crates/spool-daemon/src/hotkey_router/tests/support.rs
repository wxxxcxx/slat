use super::super::request_for_binding;
use spool_domain::{HotkeyCommand, KeyBindingTable, KeyChord};
use std::collections::HashMap;

pub(super) fn binding(source: &str) -> spool_domain::KeyBinding {
    let bindings = spool_config::parse_bindings(source).unwrap();
    KeyBindingTable::new(bindings)
        .bindings()
        .first()
        .unwrap()
        .clone()
}

pub(super) fn make_request(command: HotkeyCommand) -> spool_ipc::RPCRequest {
    request_for_binding(
        spool_domain::KeyBinding {
            chord: KeyChord::parse("ctrl+alt+grave").unwrap(),
            command,
        },
        "hotkey",
    )
}

pub(super) fn params(pairs: &[(&str, &str)]) -> Option<HashMap<String, String>> {
    Some(
        pairs
            .iter()
            .map(|(key, value)| ((*key).into(), (*value).into()))
            .collect(),
    )
}

pub(super) fn assert_request(
    command: HotkeyCommand,
    method: spool_ipc::RPCMethod,
    expected_params: Option<HashMap<String, String>>,
) {
    let request = make_request(command);
    assert_eq!(request.typed_method(), Some(method));
    assert_eq!(request.params, expected_params);
}

pub(super) fn directional_hotkey_params(direction: &str) -> Option<HashMap<String, String>> {
    params(&[
        ("operation", crate::DIRECTIONAL_HOTKEY_OPERATION),
        ("direction", direction),
    ])
}

pub(super) fn layout_insert_params(edge: &str) -> Option<HashMap<String, String>> {
    params(&[("operation", "insert"), ("edge", edge)])
}

pub(super) fn focus_params(direction: &str) -> Option<HashMap<String, String>> {
    params(&[("direction", direction)])
}
