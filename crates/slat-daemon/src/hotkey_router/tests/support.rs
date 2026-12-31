use super::super::request_for_binding;
use slat_platform_api::legacy::{HotkeyCommand, KeyBindingTable, KeyChord};
use std::collections::HashMap;

pub(super) fn binding(source: &str) -> slat_platform_api::legacy::KeyBinding {
    let bindings = slat_config::parse_bindings(source).unwrap();
    KeyBindingTable::new(bindings)
        .bindings()
        .first()
        .unwrap()
        .clone()
}

pub(super) fn make_request(command: HotkeyCommand) -> slat_ipc::RPCRequest {
    request_for_binding(
        slat_platform_api::legacy::KeyBinding {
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
    method: slat_ipc::RPCMethod,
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
