use super::{
    DumpDisplay, DumpLayer, DumpOwnerRule, DumpRect, DumpSnapshot, DumpSpace, DumpSpaceKind,
    DumpWindow, FloatingMove, RPCMethod, RPCRequest,
};

#[test]
fn typed_methods_are_the_single_wire_vocabulary() {
    for method in RPCMethod::ALL {
        assert_eq!(RPCMethod::parse(method.as_str()), Some(method));
        assert_eq!(
            RPCRequest::with_method("id", method).typed_method(),
            Some(method)
        );
    }
    for (method, wire) in [
        (RPCMethod::CreateSpace, "createSpace"),
        (RPCMethod::DestroySpace, "destroySpace"),
        (RPCMethod::MoveSpace, "moveSpace"),
    ] {
        assert_eq!(method.as_str(), wire);
        assert_eq!(RPCMethod::parse(wire), Some(method));
    }
    assert_eq!(RPCMethod::parse("custom"), None);
}

#[test]
fn floating_move_is_a_finite_pixel_command_with_the_stable_wire_name() {
    assert_eq!(
        RPCMethod::parse("floatingMove"),
        Some(RPCMethod::FloatingMove)
    );
    assert_eq!(
        FloatingMove::new(1.5, -24.0),
        Some(FloatingMove { dx: 1.5, dy: -24.0 })
    );
    assert_eq!(
        FloatingMove::new(0.0, 0.0),
        Some(FloatingMove { dx: 0.0, dy: 0.0 })
    );
    assert_eq!(FloatingMove::new(f64::NAN, 0.0), None);
    assert_eq!(FloatingMove::new(0.0, f64::INFINITY), None);
}

fn window(window_id: u32, layer: DumpLayer, slot: Option<usize>) -> DumpWindow {
    DumpWindow {
        window_id,
        space_id: 1,
        display_id: Some("main".into()),
        owner_rule: Some(DumpOwnerRule::Showing),
        live_spaces: Some(vec![1]),
        standin_real_window_id: None,
        slot,
        layer,
        app_name: None,
        pid: None,
        title: None,
        layout: None,
        real: None,
        parked_frame: None,
        parked: false,
        standin: false,
        onscreen: true,
        facts_age: None,
        visible: Some(true),
        focused: false,
        slot_ratios: Vec::new(),
        ignore_reason: None,
        rule: None,
        rule_application: None,
        rule_detail: None,
        rule_source: None,
    }
}

#[test]
fn dump_json_is_snake_case_and_missing_fields_are_null() {
    let snapshot = DumpSnapshot {
        schema: "spool-rpc-v1".into(),
        displays_readable: true,
        displays: vec![DumpDisplay {
            display_id: "main".into(),
            name: "Main".into(),
            frame: DumpRect::new(0.0, 0.0, 1920.0, 1080.0),
            active: true,
            main: true,
            spaces_readable: true,
            spaces: vec![DumpSpace {
                id: 1,
                current: true,
                engine_current: true,
                display_id: Some("main".into()),
                kind: Some(DumpSpaceKind::UserDesktop),
                owner_rule: Some(DumpOwnerRule::Showing),
                windows: vec![window(3, DumpLayer::Tiling, Some(0))],
            }],
        }],
        unowned_spaces: Vec::new(),
    };
    let value = serde_json::to_value(&snapshot).unwrap();
    assert!(value.get("display_id").is_none());
    let display = &value["displays"][0];
    assert_eq!(display["display_id"], "main");
    let space = &display["spaces"][0];
    assert_eq!(space["display_id"], "main");
    assert_eq!(space["engine_current"], true);
    assert_eq!(space["kind"], "user_desktop");
    assert_eq!(space["owner_rule"], "showing");
    let window = &space["windows"][0];
    assert_eq!(window["window_id"], 3);
    assert_eq!(window["space_id"], 1);
    assert_eq!(window["display_id"], "main");
    assert_eq!(window["owner_rule"], "showing");
    assert_eq!(window["live_spaces"], serde_json::json!([1]));
    assert!(window["app_name"].is_null());
    assert!(window["title"].is_null());
    assert!(window["layout"].is_null());
    assert!(window["standin_real_window_id"].is_null());
    assert!(window["parked_frame"].is_null());
    assert!(window["ignore_reason"].is_null());
    assert_eq!(window["onscreen"], true);
    assert_eq!(window["visible"], true);
}

#[test]
fn rule_explain_and_undo_reports_round_trip_with_their_wire_names() {
    assert_eq!(
        RPCMethod::parse("rulesExplain"),
        Some(RPCMethod::RulesExplain)
    );
    assert_eq!(RPCMethod::parse("rulesUndo"), Some(RPCMethod::RulesUndo));

    let explain = super::RuleExplainReport {
        window_id: 7,
        exists: Some(true),
        managed: false,
        rules_enabled: true,
        undone: false,
        source: Some("new".into()),
        facts: Some(super::RuleFactsReport {
            bundle_id: super::RuleFactReport {
                known: true,
                value: Some("com.example.app".into()),
            },
            app_name: super::RuleFactReport {
                known: false,
                value: None,
            },
            title: super::RuleFactReport {
                known: true,
                value: None,
            },
            subrole: super::RuleFactReport {
                known: false,
                value: None,
            },
            first_window_of_app: super::RuleFactReport {
                known: true,
                value: Some("true".into()),
            },
            fullscreen: super::RuleFactReport {
                known: true,
                value: Some("false".into()),
            },
            minimized: super::RuleFactReport {
                known: false,
                value: None,
            },
        }),
        decision: Some(super::RuleDecisionReport {
            rule: Some(super::DumpRule {
                index: 1,
                name: Some("finder-floats".into()),
                action: "floating".into(),
            }),
            application: Some("applied".into()),
            detail: None,
        }),
        notes: vec!["Spool is not managing this window".into()],
    };
    let encoded = serde_json::to_value(&explain).unwrap();
    assert_eq!(encoded["window_id"], 7);
    assert_eq!(encoded["facts"]["bundle_id"]["known"], true);
    assert_eq!(encoded["decision"]["rule"]["action"], "floating");
    assert_eq!(
        serde_json::from_value::<super::RuleExplainReport>(encoded).unwrap(),
        explain
    );

    let undo = super::RuleUndoReport {
        window_id: 7,
        outcome: "moved".into(),
        target_space: Some(1),
        from_space: Some(2),
        cleared_decision: true,
        cleared_class_override: false,
        detail: None,
    };
    let encoded = serde_json::to_value(&undo).unwrap();
    assert_eq!(encoded["outcome"], "moved");
    assert_eq!(
        serde_json::from_value::<super::RuleUndoReport>(encoded).unwrap(),
        undo
    );
}

#[test]
fn dump_space_windows_sort_tiling_by_slot_then_floating_by_window_id() {
    let mut space = DumpSpace {
        id: 1,
        current: true,
        engine_current: true,
        display_id: Some("main".into()),
        kind: Some(DumpSpaceKind::UserDesktop),
        owner_rule: Some(DumpOwnerRule::Showing),
        windows: vec![
            window(9, DumpLayer::Floating, None),
            window(2, DumpLayer::Tiling, Some(1)),
            window(5, DumpLayer::Floating, None),
            window(8, DumpLayer::Tiling, Some(0)),
        ],
    };
    space.sort_windows();
    let ids: Vec<u32> = space
        .windows
        .iter()
        .map(|window| window.window_id)
        .collect();
    assert_eq!(ids, vec![8, 2, 5, 9]);
}
