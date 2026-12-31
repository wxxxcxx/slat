use crate::rpc::fullscreen_response;
use slat_ipc::RPCMethod;
use slat_platform_api::legacy::{EngineCommandResult, FullscreenOutcome};

#[test]
fn fullscreen_rpc_methods_map_to_their_engine_commands() {
    for method in [
        RPCMethod::EnterFullscreen,
        RPCMethod::ExitFullscreen,
        RPCMethod::ToggleFullscreen,
    ] {
        assert_eq!(RPCMethod::parse(method.as_str()), Some(method));
    }
    assert_eq!(
        RPCMethod::parse("enterFullscreen"),
        Some(RPCMethod::EnterFullscreen)
    );
    assert_eq!(
        RPCMethod::parse("exitFullscreen"),
        Some(RPCMethod::ExitFullscreen)
    );
    assert_eq!(
        RPCMethod::parse("toggleFullscreen"),
        Some(RPCMethod::ToggleFullscreen)
    );
}

#[test]
fn fullscreen_rpc_response_carries_each_outcome_string() {
    for (outcome, expected) in [
        (FullscreenOutcome::Entered, "entered"),
        (FullscreenOutcome::Exited, "exited"),
        (FullscreenOutcome::AlreadyFullscreen, "alreadyFullscreen"),
        (FullscreenOutcome::NotFullscreen, "notFullscreen"),
        (FullscreenOutcome::NoFocusedWindow, "noFocusedWindow"),
        (FullscreenOutcome::Unsupported, "unsupported"),
    ] {
        let response =
            fullscreen_response("rpc-1".into(), EngineCommandResult::Fullscreen { outcome });
        assert!(response.success, "{expected}");
        assert_eq!(response.id, "rpc-1");
        assert_eq!(
            response.data,
            Some(serde_json::json!({"outcome": expected})),
            "{expected}"
        );
    }
    let unexpected = fullscreen_response(
        "rpc-2".into(),
        EngineCommandResult::Toggled {
            tiling_enabled: true,
        },
    );
    assert!(!unexpected.success);
}
