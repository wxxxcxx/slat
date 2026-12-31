use crate::lifecycle::{HOTKEY_TAP_RETRY_INTERVAL, HotkeyTapRetry, hotkey_consume_decision};
use crate::rpc::{
    DaemonStatusSnapshot, RpcAdmission, note_layout_deferral, rpc_admission, rpc_response_timeout,
    status_payload,
};
use serde_json::json;
use slat_ipc::{EngineLoopStatus, RPCMethod, RPCResponse};
use slat_platform_api::HotkeyStartReport;
use std::time::{Duration, Instant};

fn hotkey_tap_report(tap_created: bool) -> HotkeyStartReport {
    HotkeyStartReport {
        tap_created,
        local_monitor_active: !tap_created,
        tap_error: (!tap_created).then(|| "CGEventTap creation failed".to_string()),
        local_monitor_error: None,
    }
}

#[test]
fn layout_deferral_keeps_the_model_result_and_says_geometry_did_not_land() {
    let inserted = RPCResponse::success("1", json!({"status": "inserted", "slot": 0}));

    let deferred = note_layout_deferral(inserted.clone(), true);
    assert_eq!(
        deferred.data,
        Some(json!({"status": "inserted", "slot": 0, "layout": "deferred"}))
    );

    let landed = note_layout_deferral(inserted, false);
    assert_eq!(
        landed.data,
        Some(json!({"status": "inserted", "slot": 0})),
        "a landed layout must not grow a new field"
    );

    let failed = note_layout_deferral(RPCResponse::failure("2", "no window"), true);
    assert!(failed.data.is_none(), "a failure has no layout to defer");
}

#[test]
fn status_payload_exposes_engine_loop_metrics() {
    let engine_loop = EngineLoopStatus {
        target_hz: 60,
        actual_hz: 59.5,
        completed_loops: 120,
        overrun_loops: 3,
        last_frame_milliseconds: 12.5,
        max_frame_milliseconds: 31.25,
        max_frame_milliseconds_scope: "daemonLifetime".into(),
        dirty_reason_counts: std::collections::BTreeMap::from([
            ("windowAppeared".into(), 2),
            ("windowVanished".into(), 1),
        ]),
        completed_reconciles: 7,
    };

    let payload = status_payload(DaemonStatusSnapshot {
        version: "0.3.0".into(),
        tiling_enabled: true,
        effective_tiling_enabled: false,
        pause_reason: Some(slat_platform_api::legacy::PauseReason::StageManager),
        tiled_count: 3,
        floating_count: 1,
        focused_window_id: Some(slat_platform_api::legacy::WindowId(42)),
        focus_display_id: Some(slat_platform_api::legacy::DisplayId("left".into())),
        engine_loop,
        hotkey_tap: hotkey_tap_report(false),
    });

    assert_eq!(
        payload["engineLoop"],
        json!({
            "targetHz": 60,
            "actualHz": 59.5,
            "completedLoops": 120,
            "overrunLoops": 3,
            "lastFrameMilliseconds": 12.5,
            "maxFrameMilliseconds": 31.25,
            "maxFrameMillisecondsScope": "daemonLifetime",
            "dirtyReasonCounts": {
                "windowAppeared": 2,
                "windowVanished": 1,
            },
            "completedReconciles": 7,
        })
    );
    assert_eq!(payload["tilingEnabled"], true);
    assert_eq!(payload["effectiveTilingEnabled"], false);
    assert_eq!(payload["pauseReason"], "stageManager");
    assert_eq!(payload["focusDisplayID"], "left");
}

#[test]
fn status_payload_exposes_the_daemon_side_hotkey_tap_state() {
    let engine_loop = EngineLoopStatus {
        target_hz: 60,
        actual_hz: 0.0,
        completed_loops: 0,
        overrun_loops: 0,
        last_frame_milliseconds: 0.0,
        max_frame_milliseconds: 0.0,
        max_frame_milliseconds_scope: "daemonLifetime".into(),
        dirty_reason_counts: Default::default(),
        completed_reconciles: 0,
    };
    let snapshot_for = |tap_created| DaemonStatusSnapshot {
        version: "0.3.0".into(),
        tiling_enabled: true,
        effective_tiling_enabled: true,
        pause_reason: None,
        tiled_count: 0,
        floating_count: 0,
        focused_window_id: None,
        focus_display_id: None,
        engine_loop: engine_loop.clone(),
        hotkey_tap: hotkey_tap_report(tap_created),
    };

    let degraded = status_payload(snapshot_for(false));
    assert_eq!(degraded["hotkeyTapCreated"], false);
    assert_eq!(degraded["hotkeyLocalMonitorActive"], true);
    assert_eq!(
        degraded["hotkeyTapError"],
        json!("CGEventTap creation failed")
    );

    let healthy = status_payload(snapshot_for(true));
    assert_eq!(healthy["hotkeyTapCreated"], true);
    assert_eq!(healthy["hotkeyLocalMonitorActive"], false);
    assert_eq!(healthy["hotkeyTapError"], serde_json::Value::Null);
}

#[test]
fn the_hotkey_tap_retry_is_immediate_then_throttled_and_never_for_a_created_tap() {
    let now = Instant::now();
    let mut retry = HotkeyTapRetry::new();

    let degraded = hotkey_tap_report(false);
    assert!(retry.due(&degraded, now));
    assert!(
        !retry.due(
            &degraded,
            now + HOTKEY_TAP_RETRY_INTERVAL - Duration::from_millis(1)
        ),
        "within the interval no further attempt is due"
    );
    assert!(retry.due(&degraded, now + HOTKEY_TAP_RETRY_INTERVAL));

    let healthy = hotkey_tap_report(true);
    assert!(!retry.due(&healthy, now), "a created tap is never retried");
}

/// Rescue is admitted while floating geometry settles: it does not read the
/// layout, and a window stranded offscreen must not wait on it.
#[test]
fn rescue_is_admitted_while_floating_geometry_settles() {
    assert_eq!(
        rpc_admission(Some(RPCMethod::Rescue), true, None),
        RpcAdmission::Handle
    );
}

#[test]
fn unknown_method_is_classified_before_the_busy_gate() {
    assert_eq!(rpc_admission(None, true, None), RpcAdmission::Unknown);
}

#[test]
fn stage_manager_paused_rpc_admission_rejects_layout_but_allows_status_toggle_and_quit() {
    let reason = Some(slat_platform_api::legacy::PauseReason::StageManager);
    for method in [
        RPCMethod::Reconcile,
        RPCMethod::Maximize,
        RPCMethod::Focus,
        RPCMethod::Swap,
        RPCMethod::Layout,
        RPCMethod::MoveWindow,
        RPCMethod::FloatingMove,
        RPCMethod::ResizeWindow,
        RPCMethod::ToggleFloating,
        RPCMethod::SwitchSpace,
        RPCMethod::MoveContainerToSpace,
        RPCMethod::CreateSpace,
        RPCMethod::DestroySpace,
        RPCMethod::MoveSpace,
        RPCMethod::FocusDisplay,
        RPCMethod::MoveContainerToDisplay,
        RPCMethod::RulesUndo,
    ] {
        assert_eq!(
            rpc_admission(Some(method), false, reason),
            RpcAdmission::Paused(slat_platform_api::legacy::PauseReason::StageManager),
            "{method:?}"
        );
    }
    for method in [
        RPCMethod::Status,
        RPCMethod::Rescue,
        RPCMethod::Toggle,
        RPCMethod::Tree,
        RPCMethod::Dump,
        RPCMethod::RulesExplain,
        RPCMethod::CloseWindow,
        RPCMethod::QuitApp,
        RPCMethod::Quit,
        RPCMethod::EnterFullscreen,
        RPCMethod::ExitFullscreen,
        RPCMethod::ToggleFullscreen,
    ] {
        assert_eq!(
            rpc_admission(Some(method), false, reason),
            RpcAdmission::Handle
        );
    }
}

#[test]
fn long_running_rpc_methods_outlive_the_default_main_thread_timeout() {
    assert_eq!(
        rpc_response_timeout(Some(RPCMethod::Status)),
        Duration::from_secs(3)
    );
    for method in [
        RPCMethod::Reconcile,
        RPCMethod::Rescue,
        RPCMethod::SwitchSpace,
        RPCMethod::MoveContainerToSpace,
        RPCMethod::CreateSpace,
        RPCMethod::DestroySpace,
        RPCMethod::MoveSpace,
        RPCMethod::MoveContainerToDisplay,
        RPCMethod::Quit,
    ] {
        assert_eq!(
            rpc_response_timeout(Some(method)),
            Duration::from_secs(30),
            "{method:?}"
        );
    }
}

#[test]
fn floating_geometry_busy_outcomes_match_the_swift_dispatcher() {
    assert_eq!(
        rpc_admission(Some(RPCMethod::Status), true, None),
        RpcAdmission::Handle
    );
    assert_eq!(
        rpc_admission(Some(RPCMethod::Dump), true, None),
        RpcAdmission::Handle
    );
    assert_eq!(
        rpc_admission(Some(RPCMethod::RulesExplain), true, None),
        RpcAdmission::Handle,
        "rules explain is a read and stays available while geometry settles"
    );
    assert_eq!(
        rpc_admission(Some(RPCMethod::RulesUndo), true, None),
        RpcAdmission::Busy,
        "rules undo writes Space membership and waits for the settle"
    );
    assert_eq!(
        rpc_admission(Some(RPCMethod::Reconcile), true, None),
        RpcAdmission::Handle
    );
    assert_eq!(
        rpc_admission(Some(RPCMethod::MoveWindow), true, None),
        RpcAdmission::GeometryBusy
    );
    assert_eq!(
        rpc_admission(Some(RPCMethod::FloatingMove), true, None),
        RpcAdmission::GeometryBusy
    );
    assert_eq!(
        rpc_admission(Some(RPCMethod::ResizeWindow), true, None),
        RpcAdmission::GeometryBusy
    );
    assert_eq!(
        rpc_admission(Some(RPCMethod::Toggle), true, None),
        RpcAdmission::Busy
    );
    assert_eq!(
        rpc_admission(Some(RPCMethod::Toggle), false, None),
        RpcAdmission::Handle
    );
    for method in [
        RPCMethod::EnterFullscreen,
        RPCMethod::ExitFullscreen,
        RPCMethod::ToggleFullscreen,
        RPCMethod::CloseWindow,
        RPCMethod::QuitApp,
    ] {
        assert_eq!(
            rpc_admission(Some(method), true, None),
            RpcAdmission::Handle,
            "{method:?} stays available while floating geometry settles"
        );
        assert_eq!(
            rpc_response_timeout(Some(method)),
            Duration::from_secs(3),
            "{method:?}"
        );
    }
}

/// A Space switch pumps the main run loop so its own chord can clear the
/// hotkey tap. That makes the tap callback reachable while the RPC handler
/// already mutably borrows the engine. Production models that as
/// `maximize_eligible = None`; the real decision function must consume
/// rather than panic or leak the press.
#[test]
fn hotkey_decisions_consume_every_action_even_when_the_engine_is_engaged() {
    use slat_platform_api::legacy::HotkeyAction;

    // `None` is the engaged-engine value the callback produces on
    // `try_borrow` failure.
    assert!(
        hotkey_consume_decision(HotkeyAction::Maximize, None),
        "an engaged engine must still consume Maximize, not leak it"
    );
    assert!(
        hotkey_consume_decision(HotkeyAction::SwitchSpace, None),
        "every unconditional action consumes regardless of the engine"
    );
    // A reachable engine still narrows conditional actions to their eligibility.
    for action in [
        HotkeyAction::Maximize,
        HotkeyAction::EnterFullscreen,
        HotkeyAction::ExitFullscreen,
        HotkeyAction::ToggleFullscreen,
    ] {
        assert!(
            hotkey_consume_decision(action, None),
            "an engaged engine must still consume {action:?}"
        );
        assert!(hotkey_consume_decision(action, Some(true)), "{action:?}");
        assert!(
            !hotkey_consume_decision(action, Some(false)),
            "{action:?} passes through only on an explicit ineligible focus"
        );
    }
}
