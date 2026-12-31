use crate::rpc::{
    DIRECTIONAL_HOTKEY_OPERATION, LayoutRequest, SwapRequest, parse_layout_request,
    parse_swap_request,
};
use slat_ipc::RPCMethod;
use std::collections::HashMap;

#[test]
fn swap_parameters_require_one_unambiguous_form() {
    assert_eq!(
        parse_swap_request(Some(&HashMap::from([("direction".into(), "left".into())]))),
        Some(SwapRequest::Direction(
            slat_platform_api::legacy::FocusDirection::Left
        ))
    );
    assert_eq!(
        parse_swap_request(Some(&HashMap::from([
            ("direction".into(), "left".into()),
            ("scope".into(), "window".into()),
        ]))),
        Some(SwapRequest::WindowDirection(
            slat_platform_api::legacy::FocusDirection::Left
        ))
    );
    assert_eq!(
        parse_swap_request(Some(&HashMap::from([
            ("containerA".into(), "t:1".into()),
            ("containerB".into(), "t:2".into())
        ]))),
        Some(SwapRequest::Containers(
            slat_platform_api::legacy::ContainerId::tiling(slat_platform_api::legacy::NodeId(1)),
            slat_platform_api::legacy::ContainerId::tiling(slat_platform_api::legacy::NodeId(2)),
        ))
    );
    for mixed in [
        HashMap::from([
            ("direction".into(), "left".into()),
            ("containerA".into(), "t:1".into()),
            ("containerB".into(), "t:2".into()),
        ]),
        HashMap::from([
            ("containerA".into(), "t:1".into()),
            ("containerB".into(), "t:2".into()),
            ("extra".into(), "value".into()),
        ]),
        HashMap::from([("containerA".into(), "t:1".into())]),
    ] {
        assert_eq!(parse_swap_request(Some(&mixed)), None);
    }
}

#[test]
fn directional_hotkey_router_request_reaches_the_directional_parser() {
    let binding = slat_platform_api::legacy::KeyBinding {
        chord: slat_platform_api::legacy::KeyChord::parse("alt+shift+h").unwrap(),
        command: slat_platform_api::legacy::HotkeyCommand::Swap(
            slat_platform_api::legacy::FocusDirection::Left,
        ),
    };
    let request = crate::hotkey_router::request_for_binding(binding, "hotkey");
    assert_eq!(request.typed_method(), Some(RPCMethod::Layout));
    assert_eq!(
        parse_layout_request(request.params.as_ref()),
        Some(LayoutRequest::DirectionalHotkey(
            slat_platform_api::legacy::FocusDirection::Left
        ))
    );
}

#[test]
fn layout_parameters_are_typed_swap_or_insert_requests() {
    assert_eq!(
        parse_layout_request(Some(&HashMap::from([
            ("operation".into(), "swap".into()),
            ("direction".into(), "left".into()),
        ]))),
        Some(LayoutRequest::Swap(
            slat_platform_api::legacy::FocusDirection::Left
        ))
    );
    assert_eq!(
        parse_layout_request(Some(&HashMap::from([
            ("operation".into(), DIRECTIONAL_HOTKEY_OPERATION.into()),
            ("direction".into(), "left".into()),
        ]))),
        Some(LayoutRequest::DirectionalHotkey(
            slat_platform_api::legacy::FocusDirection::Left
        ))
    );
    assert_eq!(
        parse_layout_request(Some(&HashMap::from([
            ("operation".into(), "insert".into()),
            ("windowId".into(), "42".into()),
            ("slot".into(), "3".into()),
        ]))),
        Some(LayoutRequest::InsertWindow {
            window_id: slat_platform_api::legacy::WindowId(42),
            slot: 3,
        })
    );
    assert_eq!(
        parse_layout_request(Some(&HashMap::from([
            ("operation".into(), "insert".into()),
            ("edge".into(), "last".into()),
        ]))),
        Some(LayoutRequest::InsertFocused(
            slat_platform_api::legacy::ChainEdge::Last
        ))
    );
    assert_eq!(
        parse_layout_request(Some(&HashMap::from([
            ("operation".into(), "profileSet".into()),
            ("slot".into(), "1".into()),
            ("ratio".into(), "0.4".into()),
        ]))),
        Some(LayoutRequest::ProfileSet {
            slot: 1,
            ratio: 0.4,
        })
    );
    assert_eq!(
        parse_layout_request(Some(&HashMap::from([
            ("operation".into(), "reset".into(),)
        ]))),
        Some(LayoutRequest::ProfileReset)
    );
    for (operation, action) in [
        (
            "ratioCycle",
            slat_platform_api::legacy::LayoutRatioAction::Cycle,
        ),
        (
            "ratioGrow",
            slat_platform_api::legacy::LayoutRatioAction::Grow,
        ),
        (
            "ratioShrink",
            slat_platform_api::legacy::LayoutRatioAction::Shrink,
        ),
    ] {
        assert_eq!(
            parse_layout_request(Some(&HashMap::from([(
                "operation".into(),
                operation.into(),
            )]))),
            Some(LayoutRequest::Ratio(action))
        );
        assert_eq!(
            parse_layout_request(Some(&HashMap::from([
                ("operation".into(), operation.into()),
                ("ratio".into(), "0.5".into()),
            ]))),
            None,
            "ratio operations accept no extra fields"
        );
    }
    assert_eq!(
        parse_layout_request(Some(&HashMap::from([(
            "operation".into(),
            "undoReset".into(),
        )]))),
        Some(LayoutRequest::ProfileUndoReset)
    );
    for invalid in [
        HashMap::new(),
        HashMap::from([("direction".into(), "left".into())]),
        HashMap::from([
            ("operation".into(), "swap".into()),
            ("direction".into(), "diagonal".into()),
        ]),
        HashMap::from([
            ("operation".into(), "insert".into()),
            ("windowId".into(), "not-a-window".into()),
            ("slot".into(), "3".into()),
        ]),
        HashMap::from([
            ("operation".into(), "insert".into()),
            ("windowId".into(), "42".into()),
            ("slot".into(), "-1".into()),
        ]),
        HashMap::from([
            ("operation".into(), "insert".into()),
            ("edge".into(), "middle".into()),
        ]),
        HashMap::from([
            ("operation".into(), "profileSet".into()),
            ("slot".into(), "0".into()),
            ("ratio".into(), "0".into()),
        ]),
        HashMap::from([
            ("operation".into(), "profileSet".into()),
            ("slot".into(), "0".into()),
            ("ratio".into(), "1".into()),
        ]),
        HashMap::from([
            ("operation".into(), "profileSet".into()),
            ("slot".into(), "0".into()),
            ("ratio".into(), "NaN".into()),
        ]),
    ] {
        assert_eq!(parse_layout_request(Some(&invalid)), None);
    }
}
