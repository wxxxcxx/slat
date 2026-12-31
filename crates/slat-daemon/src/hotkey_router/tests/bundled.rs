use super::super::request_for_binding;
use super::support::{
    binding, directional_hotkey_params, focus_params, layout_insert_params, params,
};
use slat_platform_api::legacy::KeyChord;

#[test]
fn toml_configuration_reaches_the_canonical_command_request() {
    let binding = binding(r#"keys = [{ chord = "ctrl+alt+grave", action = "toggleTiling" }]"#);
    let chord = KeyChord::parse("ctrl+alt+grave").unwrap();
    assert_eq!(binding.chord, chord);

    let request = request_for_binding(binding, "hotkey-1");

    assert_eq!(request.id, "hotkey-1");
    assert_eq!(request.method, "toggle");
    assert_eq!(request.params, None);
}

#[test]
fn bundled_default_file_loads_expected_bindings_and_routes_each_one() {
    let bindings = slat_config::parse_bindings(slat_config::bundled_default()).unwrap();
    let expected = [
        ("alt+r", slat_ipc::RPCMethod::Reconcile, None),
        ("alt+h", slat_ipc::RPCMethod::Focus, focus_params("left")),
        ("alt+l", slat_ipc::RPCMethod::Focus, focus_params("right")),
        ("alt+k", slat_ipc::RPCMethod::Focus, focus_params("up")),
        ("alt+j", slat_ipc::RPCMethod::Focus, focus_params("down")),
        (
            "alt+home",
            slat_ipc::RPCMethod::Focus,
            focus_params("first"),
        ),
        ("alt+end", slat_ipc::RPCMethod::Focus, focus_params("last")),
        ("alt+f", slat_ipc::RPCMethod::ToggleFloating, None),
        (
            "alt+g",
            slat_ipc::RPCMethod::Focus,
            focus_params("toggleLayer"),
        ),
        ("alt+enter", slat_ipc::RPCMethod::Maximize, None),
        (
            "alt+shift+enter",
            slat_ipc::RPCMethod::ToggleFullscreen,
            None,
        ),
        ("alt+w", slat_ipc::RPCMethod::CloseWindow, None),
        ("alt+q", slat_ipc::RPCMethod::QuitApp, None),
        (
            "alt+0",
            slat_ipc::RPCMethod::Layout,
            params(&[("operation", "ratioCycle")]),
        ),
        (
            "alt+equal",
            slat_ipc::RPCMethod::Layout,
            params(&[("operation", "ratioGrow")]),
        ),
        (
            "alt+minus",
            slat_ipc::RPCMethod::Layout,
            params(&[("operation", "ratioShrink")]),
        ),
        (
            "alt+shift+h",
            slat_ipc::RPCMethod::Layout,
            directional_hotkey_params("left"),
        ),
        (
            "alt+shift+l",
            slat_ipc::RPCMethod::Layout,
            directional_hotkey_params("right"),
        ),
        (
            "alt+shift+k",
            slat_ipc::RPCMethod::Layout,
            directional_hotkey_params("up"),
        ),
        (
            "alt+shift+j",
            slat_ipc::RPCMethod::Layout,
            directional_hotkey_params("down"),
        ),
        (
            "alt+shift+home",
            slat_ipc::RPCMethod::Layout,
            layout_insert_params("first"),
        ),
        (
            "alt+shift+end",
            slat_ipc::RPCMethod::Layout,
            layout_insert_params("last"),
        ),
        (
            "alt+[",
            slat_ipc::RPCMethod::SwitchSpace,
            params(&[("direction", "prev")]),
        ),
        (
            "alt+]",
            slat_ipc::RPCMethod::SwitchSpace,
            params(&[("direction", "next")]),
        ),
        (
            "alt+shift+[",
            slat_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("direction", "prev"), ("follow", "true")]),
        ),
        (
            "alt+shift+]",
            slat_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("direction", "next"), ("follow", "true")]),
        ),
        ("ctrl+alt+n", slat_ipc::RPCMethod::CreateSpace, None),
        (
            "ctrl+alt+backspace",
            slat_ipc::RPCMethod::DestroySpace,
            None,
        ),
        (
            "ctrl+alt+[",
            slat_ipc::RPCMethod::MoveSpace,
            params(&[("direction", "prev")]),
        ),
        (
            "ctrl+alt+]",
            slat_ipc::RPCMethod::MoveSpace,
            params(&[("direction", "next")]),
        ),
        (
            "alt+1",
            slat_ipc::RPCMethod::SwitchSpace,
            params(&[("index", "1")]),
        ),
        (
            "alt+2",
            slat_ipc::RPCMethod::SwitchSpace,
            params(&[("index", "2")]),
        ),
        (
            "alt+3",
            slat_ipc::RPCMethod::SwitchSpace,
            params(&[("index", "3")]),
        ),
        (
            "alt+4",
            slat_ipc::RPCMethod::SwitchSpace,
            params(&[("index", "4")]),
        ),
        (
            "alt+5",
            slat_ipc::RPCMethod::SwitchSpace,
            params(&[("index", "5")]),
        ),
        (
            "alt+6",
            slat_ipc::RPCMethod::SwitchSpace,
            params(&[("index", "6")]),
        ),
        (
            "alt+7",
            slat_ipc::RPCMethod::SwitchSpace,
            params(&[("index", "7")]),
        ),
        (
            "alt+8",
            slat_ipc::RPCMethod::SwitchSpace,
            params(&[("index", "8")]),
        ),
        (
            "alt+9",
            slat_ipc::RPCMethod::SwitchSpace,
            params(&[("index", "9")]),
        ),
        (
            "alt+shift+1",
            slat_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("index", "1"), ("follow", "true")]),
        ),
        (
            "alt+shift+2",
            slat_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("index", "2"), ("follow", "true")]),
        ),
        (
            "alt+shift+3",
            slat_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("index", "3"), ("follow", "true")]),
        ),
        (
            "alt+shift+4",
            slat_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("index", "4"), ("follow", "true")]),
        ),
        (
            "alt+shift+5",
            slat_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("index", "5"), ("follow", "true")]),
        ),
        (
            "alt+shift+6",
            slat_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("index", "6"), ("follow", "true")]),
        ),
        (
            "alt+shift+7",
            slat_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("index", "7"), ("follow", "true")]),
        ),
        (
            "alt+shift+8",
            slat_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("index", "8"), ("follow", "true")]),
        ),
        (
            "alt+shift+9",
            slat_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("index", "9"), ("follow", "true")]),
        ),
        (
            "ctrl+alt+h",
            slat_ipc::RPCMethod::FocusDisplay,
            params(&[("direction", "left")]),
        ),
        (
            "ctrl+alt+l",
            slat_ipc::RPCMethod::FocusDisplay,
            params(&[("direction", "right")]),
        ),
        (
            "ctrl+alt+k",
            slat_ipc::RPCMethod::FocusDisplay,
            params(&[("direction", "up")]),
        ),
        (
            "ctrl+alt+j",
            slat_ipc::RPCMethod::FocusDisplay,
            params(&[("direction", "down")]),
        ),
        (
            "ctrl+alt+shift+h",
            slat_ipc::RPCMethod::MoveContainerToDisplay,
            params(&[("direction", "left")]),
        ),
        (
            "ctrl+alt+shift+l",
            slat_ipc::RPCMethod::MoveContainerToDisplay,
            params(&[("direction", "right")]),
        ),
        (
            "ctrl+alt+shift+k",
            slat_ipc::RPCMethod::MoveContainerToDisplay,
            params(&[("direction", "up")]),
        ),
        (
            "ctrl+alt+shift+j",
            slat_ipc::RPCMethod::MoveContainerToDisplay,
            params(&[("direction", "down")]),
        ),
        ("ctrl+alt+shift+cmd+q", slat_ipc::RPCMethod::Quit, None),
    ];
    assert_eq!(bindings.len(), 57);
    assert_eq!(bindings.len(), expected.len());
    for (binding, (chord, method, expected_params)) in bindings.into_iter().zip(expected) {
        assert_eq!(binding.chord, KeyChord::parse(chord).unwrap());
        let request = request_for_binding(binding, "default-hotkey");
        assert_eq!(request.typed_method(), Some(method), "chord {chord}");
        assert_eq!(request.params, expected_params, "chord {chord}");
    }
}
