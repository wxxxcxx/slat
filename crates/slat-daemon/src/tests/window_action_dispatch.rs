use crate::rpc::window_action_response;
use slat_ipc::RPCMethod;
use slat_platform_api::legacy::{CloseWindowOutcome, EngineCommandResult, QuitAppOutcome};

#[test]
fn window_action_rpc_methods_round_trip_their_names() {
    for (name, method) in [
        ("closeWindow", RPCMethod::CloseWindow),
        ("quitApp", RPCMethod::QuitApp),
    ] {
        assert_eq!(RPCMethod::parse(name), Some(method));
        assert_eq!(method.as_str(), name);
        assert!(RPCMethod::ALL.contains(&method));
    }
}

#[test]
fn window_action_rpc_response_carries_each_outcome_string() {
    for (outcome, expected) in [
        (CloseWindowOutcome::Closed, "closed"),
        (CloseWindowOutcome::NoFocusedWindow, "noFocusedWindow"),
        (CloseWindowOutcome::Unsupported, "unsupported"),
    ] {
        let response =
            window_action_response("rpc-1".into(), EngineCommandResult::CloseWindow { outcome });
        assert!(response.success, "{expected}");
        assert_eq!(
            response.data,
            Some(serde_json::json!({"outcome": expected}))
        );
    }
    for (outcome, expected) in [
        (QuitAppOutcome::Terminated, "terminated"),
        (QuitAppOutcome::NoFrontmostApp, "noFrontmostApp"),
        (QuitAppOutcome::Protected, "protected"),
        (QuitAppOutcome::Unsupported, "unsupported"),
    ] {
        let response =
            window_action_response("rpc-2".into(), EngineCommandResult::QuitApp { outcome });
        assert!(response.success, "{expected}");
        assert_eq!(
            response.data,
            Some(serde_json::json!({"outcome": expected}))
        );
    }
    let unexpected = window_action_response(
        "rpc-3".into(),
        EngineCommandResult::Toggled {
            tiling_enabled: true,
        },
    );
    assert!(!unexpected.success);
}
