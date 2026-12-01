use super::super::{
    DaemonDetails, DaemonStatus, LocalStatus, StatusWindow, collect_local, daemon_from_response,
    render_status,
};
use super::support::{FakeDesktop, daemon_details, status_display, window};
use serde_json::json;
use spool_domain::{PermissionStatus, ReadError, WindowId, WindowLayer};
use spool_ipc::RPCResponse;

#[test]
fn daemon_absent_still_renders_local_permissions_and_windows() {
    let (window, live, limits) = window();
    let desktop = FakeDesktop {
        windows_result: Ok(vec![(window, live, limits)]),
        accessibility: true,
    };
    let output = render_status(
        &collect_local(&desktop),
        &DaemonStatus::NotRunning,
        "/tmp/test.sock",
    );
    assert!(output.contains("⚪️ Not Running"));
    assert!(output.contains("✅ Granted"));
    assert!(output.contains("⚠️ Optional (Previews)"));
    assert!(output.contains("[#42] Editor: \"Notes\""));
    assert!(output.contains("900x600 at (10, 20)"));
    assert!(output.contains("Min: 320x200 | Max: nonex1400"));
    assert!(output.contains("Displays and Spaces:"));
    assert!(output.contains("Built-in Display active [main-display]"));
    assert!(output.contains("Spaces (2): [7, 8] | Current: #7"));
    assert!(
        output.contains("Focus Display: unavailable (daemon is not running)"),
        "{output}"
    );
    assert!(!output.contains("Pointer:"));
}

#[test]
fn daemon_payload_is_merged_after_local_reads() {
    let (window, live, limits) = window();
    let desktop = FakeDesktop {
        windows_result: Ok(vec![(window, live, limits)]),
        accessibility: true,
    };
    let daemon = DaemonStatus::Active(Ok(Box::new(DaemonDetails {
        version: "0.5.0".into(),
        schema: spool_ipc::RPC_SCHEMA.into(),
        tiling_enabled: true,
        effective_tiling_enabled: false,
        pause_reason: Some("stageManager".into()),
        managed_windows: "3".into(),
        focused_window: "42".into(),
        focus_display: Some("main-display".into()),
        engine_loop: None,
        hotkey_tap: None,
    })));
    let output = render_status(&collect_local(&desktop), &daemon, "/tmp/spool.sock");
    assert!(output.contains("🟢 Active (/tmp/spool.sock)"));
    assert!(output.contains("Version:         0.5.0"));
    assert!(output.contains("Schema:          spool-rpc-v1"));
    assert!(output.contains("Managed Windows: 3"));
    assert!(output.contains("User Tiling:     Enabled"));
    assert!(output.contains("Effective Tiling: Paused"));
    assert!(output.contains("Pause Reason:    stageManager"));
    assert!(
        output.contains("Focus Display: Built-in Display [main-display]"),
        "{output}"
    );
}

/// The daemon's own hotkey tap state decides whether global chords are
/// intercepted at all; the CLI renders it instead of leaving the reader
/// with the misleading local Accessibility line only.
#[test]
fn status_shows_the_daemon_side_hotkey_tap_state() {
    let desktop = FakeDesktop {
        windows_result: Ok(Vec::new()),
        accessibility: true,
    };
    let local = collect_local(&desktop);
    let payload_for = |tap_created: bool, with_tap_field: bool| {
        let mut data = json!({
            "version": "0.3.0",
            "schema": spool_ipc::RPC_SCHEMA,
            "tilingEnabled": true,
            "effectiveTilingEnabled": true,
            "managedWindows": "0",
            "focusedWindowID": "none",
        });
        if with_tap_field {
            data["hotkeyTapCreated"] = json!(tap_created);
            data["hotkeyLocalMonitorActive"] = json!(!tap_created);
            if !tap_created {
                data["hotkeyTapError"] = json!("CGEventTap creation failed");
            }
        }
        data
    };

    let degraded = daemon_from_response(RPCResponse::success("1", payload_for(false, true)));
    let output = render_status(&local, &degraded, "/tmp/spool.sock");
    assert!(
        output.contains(
            "Hotkey Tap:      ❌ not created (CGEventTap creation failed, local-monitor fallback active)"
        ),
        "{output}"
    );
    assert!(output.contains("global hotkeys are inert"), "{output}");

    let healthy = daemon_from_response(RPCResponse::success("2", payload_for(true, true)));
    let output = render_status(&local, &healthy, "/tmp/spool.sock");
    assert!(output.contains("Hotkey Tap:      ✅ created"), "{output}");

    let older_daemon = daemon_from_response(RPCResponse::success("3", payload_for(true, false)));
    let output = render_status(&local, &older_daemon, "/tmp/spool.sock");
    assert!(!output.contains("Hotkey Tap:"), "{output}");
}

/// The focus display comes from the daemon; an absent answer stays
/// unavailable instead of being filled in with the main or active display.
#[test]
fn status_reports_the_daemon_focus_display_without_guessing() {
    let desktop = FakeDesktop {
        windows_result: Ok(Vec::new()),
        accessibility: true,
    };
    let local = collect_local(&desktop);

    let missing = DaemonStatus::Active(Ok(Box::new(daemon_details(None))));
    let output = render_status(&local, &missing, "/tmp/spool.sock");
    assert!(
        output.contains("Focus Display: unavailable (daemon reported no focus display)"),
        "{output}"
    );

    let unlisted = DaemonStatus::Active(Ok(Box::new(daemon_details(Some("gone")))));
    let output = render_status(&local, &unlisted, "/tmp/spool.sock");
    assert!(
        output.contains("Focus Display: [gone] (not in the current display inventory)"),
        "{output}"
    );
}

/// Every display gets its own count and current Space, and the focus
/// display is named from the daemon answer.
#[test]
fn status_summarizes_each_fake_display_and_names_the_focus_display() {
    let local = LocalStatus {
        permissions: PermissionStatus {
            accessibility_granted: true,
            screen_capture_granted: false,
        },
        displays: Ok(vec![
            status_display("left", "Left", true, 1, vec![1]),
            status_display("right", "Right", false, 2, vec![2, 3]),
        ]),
        windows: Ok(Vec::new()),
    };
    let daemon = DaemonStatus::Active(Ok(Box::new(daemon_details(Some("right")))));

    let output = render_status(&local, &daemon, "/tmp/spool.sock");
    assert!(output.contains("Left active [left]"), "{output}");
    assert!(output.contains("Spaces (1): [1] | Current: #1"), "{output}");
    assert!(output.contains("  - Right [right]"), "{output}");
    assert!(
        output.contains("Spaces (2): [2, 3] | Current: #2"),
        "{output}"
    );
    assert!(output.contains("Focus Display: Right [right]"), "{output}");
}

#[test]
fn accessibility_denial_is_not_rendered_as_an_empty_window_list() {
    let desktop = FakeDesktop {
        windows_result: Err(ReadError::AccessibilityDenied),
        accessibility: false,
    };
    let output = render_status(
        &collect_local(&desktop),
        &DaemonStatus::NotRunning,
        "/tmp/spool.sock",
    );
    assert!(output.contains("❌ Denied"));
    assert!(output.contains("Window list unavailable: Accessibility permission is not granted"));
    assert!(!output.contains("No visible application windows detected"));
}

#[test]
fn a_real_empty_window_list_keeps_its_original_message() {
    let desktop = FakeDesktop {
        windows_result: Ok(Vec::new()),
        accessibility: true,
    };
    let output = render_status(
        &collect_local(&desktop),
        &DaemonStatus::NotRunning,
        "/tmp/spool.sock",
    );
    assert!(output.contains("No visible application windows detected"));
    assert!(!output.contains("Window list unavailable"));
}

#[test]
fn daemon_engine_loop_metrics_are_parsed_and_rendered() {
    let desktop = FakeDesktop {
        windows_result: Ok(Vec::new()),
        accessibility: true,
    };
    let response = RPCResponse::success(
        "status",
        json!({
            "version": "0.3.0",
            "schema": "spool-rpc-v1",
            "tilingEnabled": true,
            "managedWindows": "4",
            "focusedWindowID": "42",
            "engineLoop": {
                "targetHz": 60,
                "actualHz": 59.5,
                "completedLoops": 120,
                "overrunLoops": 3,
                "lastFrameMilliseconds": 12.5,
                "maxFrameMilliseconds": 31.25,
                "maxFrameMillisecondsScope": "daemonLifetime",
                "dirtyReasonCounts": {
                    "windowAppeared": 2,
                    "windowVanished": 1
                },
                "completedReconciles": 7
            }
        }),
    );

    let daemon = daemon_from_response(response);
    match &daemon {
        DaemonStatus::Active(Ok(details)) => {
            let engine_loop = details.engine_loop.as_ref().expect("engine loop metrics");
            assert_eq!(engine_loop.target_hz, 60);
            assert_eq!(engine_loop.actual_hz, 59.5);
            assert_eq!(engine_loop.completed_loops, 120);
            assert_eq!(engine_loop.overrun_loops, 3);
            assert_eq!(engine_loop.max_frame_milliseconds_scope, "daemonLifetime");
            assert_eq!(
                engine_loop.dirty_reason_counts.get("windowAppeared"),
                Some(&2)
            );
            assert_eq!(engine_loop.completed_reconciles, 7);
        }
        other => panic!("unexpected daemon status: {other:?}"),
    }

    let output = render_status(&collect_local(&desktop), &daemon, "/tmp/spool.sock");
    assert!(output.contains("Engine Loop:"));
    assert!(
        output.contains("60.0 Hz target / 59.5 Hz actual"),
        "{output}"
    );
    assert!(output.contains("Loop Overruns:"));
    assert!(output.contains("Max Loop Time:"));
    assert!(output.contains("31.25 ms"));
    assert!(output.contains("daemon lifetime"), "{output}");
    assert!(output.contains("Completed Reconciles: 7"), "{output}");
}

#[test]
fn daemon_payload_without_engine_loop_still_renders_existing_status_fields() {
    let desktop = FakeDesktop {
        windows_result: Ok(Vec::new()),
        accessibility: true,
    };
    let response = RPCResponse::success(
        "status",
        json!({
            "version": "0.2.0",
            "schema": "spool-rpc-v1",
            "tilingEnabled": false,
            "managedWindows": "7",
            "focusedWindowID": "none"
        }),
    );

    let daemon = daemon_from_response(response);
    let output = render_status(&collect_local(&desktop), &daemon, "/tmp/spool.sock");

    assert!(output.contains("Version:         0.2.0"));
    assert!(output.contains("Managed Windows: 7"));
    assert!(output.contains("Effective Tiling: Paused"));
    assert!(output.contains("Pause Reason:    none"));
    assert!(!output.contains("Engine Loop:"));
}

#[test]
fn stage_manager_pause_fields_preserve_the_user_tiling_intent() {
    let response = RPCResponse::success(
        "status",
        json!({
            "version": "0.3.0",
            "schema": "spool-rpc-v1",
            "tilingEnabled": true,
            "effectiveTilingEnabled": false,
            "pauseReason": "stageManager",
            "managedWindows": "2",
            "focusedWindowID": "none"
        }),
    );

    match daemon_from_response(response) {
        DaemonStatus::Active(Ok(details)) => {
            assert!(details.tiling_enabled);
            assert!(!details.effective_tiling_enabled);
            assert_eq!(details.pause_reason.as_deref(), Some("stageManager"));
        }
        other => panic!("unexpected daemon status: {other:?}"),
    }
}

#[test]
fn older_engine_loop_payload_defaults_new_diagnostic_fields() {
    let response = RPCResponse::success(
        "status",
        json!({
            "version": "0.3.0",
            "tilingEnabled": true,
            "managedWindows": "4",
            "focusedWindowID": "none",
            "engineLoop": {
                "targetHz": 60,
                "actualHz": 59.5,
                "completedLoops": 120,
                "overrunLoops": 3,
                "lastFrameMilliseconds": 12.5,
                "maxFrameMilliseconds": 31.25
            }
        }),
    );

    match daemon_from_response(response) {
        DaemonStatus::Active(Ok(details)) => {
            let engine_loop = details.engine_loop.as_ref().expect("engine loop metrics");
            assert_eq!(engine_loop.max_frame_milliseconds_scope, "daemonLifetime");
            assert!(engine_loop.dirty_reason_counts.is_empty());
            assert_eq!(engine_loop.completed_reconciles, 0);
        }
        other => panic!("unexpected daemon status: {other:?}"),
    }
}

#[test]
fn daemon_payload_parser_accepts_numeric_window_counts() {
    let response = RPCResponse::success(
        "status",
        json!({
            "version": "0.5.0",
            "tilingEnabled": false,
            "managedWindows": 7,
            "focusedWindowID": "none"
        }),
    );
    match daemon_from_response(response) {
        DaemonStatus::Active(Ok(details)) => {
            assert_eq!(details.managed_windows, "7");
            assert!(!details.tiling_enabled);
        }
        other => panic!("unexpected daemon status: {other:?}"),
    }
}

#[test]
fn status_window_keeps_layer_and_app_facts_outside_output_helpers() {
    let (window, live, limits) = window();
    let status = StatusWindow {
        id: window.id,
        app_name: window.app_name.clone(),
        layer: window.layer,
        live: Ok(Some(live)),
        limits: Ok(limits),
    };
    assert_eq!(status.id, WindowId(42));
    assert_eq!(status.app_name.as_deref(), Some("Editor"));
    assert_eq!(status.live.unwrap().unwrap().layer(), WindowLayer::Normal);
}
