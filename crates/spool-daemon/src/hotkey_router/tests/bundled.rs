use super::super::request_for_binding;
use super::support::{
    binding, directional_hotkey_params, focus_params, layout_insert_params, params,
};
use spool_domain::KeyChord;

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
            "alt+shift+enter",
            spool_ipc::RPCMethod::ToggleFullscreen,
            None,
        ),
        ("alt+w", spool_ipc::RPCMethod::CloseWindow, None),
        ("alt+q", spool_ipc::RPCMethod::QuitApp, None),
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
            params(&[("direction", "prev"), ("follow", "true")]),
        ),
        (
            "alt+shift+]",
            spool_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("direction", "next"), ("follow", "true")]),
        ),
        ("ctrl+alt+n", spool_ipc::RPCMethod::CreateSpace, None),
        (
            "ctrl+alt+backspace",
            spool_ipc::RPCMethod::DestroySpace,
            None,
        ),
        (
            "ctrl+alt+[",
            spool_ipc::RPCMethod::MoveSpace,
            params(&[("direction", "prev")]),
        ),
        (
            "ctrl+alt+]",
            spool_ipc::RPCMethod::MoveSpace,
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
            params(&[("index", "1"), ("follow", "true")]),
        ),
        (
            "alt+shift+2",
            spool_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("index", "2"), ("follow", "true")]),
        ),
        (
            "alt+shift+3",
            spool_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("index", "3"), ("follow", "true")]),
        ),
        (
            "alt+shift+4",
            spool_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("index", "4"), ("follow", "true")]),
        ),
        (
            "alt+shift+5",
            spool_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("index", "5"), ("follow", "true")]),
        ),
        (
            "alt+shift+6",
            spool_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("index", "6"), ("follow", "true")]),
        ),
        (
            "alt+shift+7",
            spool_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("index", "7"), ("follow", "true")]),
        ),
        (
            "alt+shift+8",
            spool_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("index", "8"), ("follow", "true")]),
        ),
        (
            "alt+shift+9",
            spool_ipc::RPCMethod::MoveContainerToSpace,
            params(&[("index", "9"), ("follow", "true")]),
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
    assert_eq!(bindings.len(), 57);
    assert_eq!(bindings.len(), expected.len());
    for (binding, (chord, method, expected_params)) in bindings.into_iter().zip(expected) {
        assert_eq!(binding.chord, KeyChord::parse(chord).unwrap());
        let request = request_for_binding(binding, "default-hotkey");
        assert_eq!(request.typed_method(), Some(method), "chord {chord}");
        assert_eq!(request.params, expected_params, "chord {chord}");
    }
}
