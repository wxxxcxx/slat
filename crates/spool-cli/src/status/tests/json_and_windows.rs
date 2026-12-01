use super::super::{DaemonStatus, render_status_json, render_windows};
use super::support::daemon_details;
use crate::dump::tests::{dual_display_snapshot, floating_window, single_space, tiling_window};
use serde_json::json;

#[test]
fn status_windows_text_prints_the_single_display_layout() {
    let output = render_windows(&single_space(vec![
        tiling_window(4, 0, true),
        floating_window(9),
    ]));
    assert!(output.contains("Dump (schema spool-rpc-v1)"), "{output}");
    assert!(output.contains("Display main \"Main\""), "{output}");
    assert!(output.contains("Space #1"), "{output}");
    assert!(
        output.contains("#4") && output.contains("tiling"),
        "{output}"
    );
    assert!(
        output.contains("#9") && output.contains("floating"),
        "{output}"
    );
    assert!(output.contains("layout=0,25 960x1055"), "{output}");
}

#[test]
fn status_windows_text_prints_both_fake_displays_and_unowned_spaces() {
    let output = render_windows(&dual_display_snapshot());
    assert!(output.contains("Display left \"Left\""), "{output}");
    assert!(output.contains("Display right \"Right\""), "{output}");
    assert!(output.contains("Space #1"), "{output}");
    assert!(output.contains("Space #2"), "{output}");
    assert!(
        output.contains("Unowned Spaces (no display lists them)"),
        "{output}"
    );
    assert!(output.contains("live=[]"), "{output}");
}

#[test]
fn status_json_keeps_daemon_keys_and_appends_the_layout_snapshot() {
    let payload = json!({
        "daemon": "running",
        "version": "0.5.0",
        "schema": "spool-rpc-v1",
        "tilingEnabled": true,
        "managedWindows": "2",
        "focusedWindowID": "4",
        "focusDisplayID": "main",
    });
    let daemon = DaemonStatus::Active(Ok(Box::new(daemon_details(Some("main")))));

    let json = render_status_json(
        Some(payload.clone()),
        &daemon,
        Some(&single_space(vec![
            tiling_window(4, 0, true),
            floating_window(9),
        ])),
    )
    .unwrap();
    for (key, value) in payload.as_object().unwrap() {
        assert_eq!(&json[key], value, "status key '{key}' changed");
    }
    let windows = &json["windows"];
    assert_eq!(windows["schema"], "spool-rpc-v1");
    assert_eq!(windows["displays"][0]["display_id"], "main");
    assert_eq!(windows["displays"][0]["spaces"][0]["owner_rule"], "showing");
    assert_eq!(
        windows["displays"][0]["spaces"][0]["windows"][0]["window_id"],
        4
    );
    assert_eq!(
        windows["displays"][0]["spaces"][0]["windows"][1]["layer"],
        "floating"
    );
}

#[test]
fn status_json_with_windows_reports_both_fake_displays_and_ownership() {
    let daemon = DaemonStatus::Active(Ok(Box::new(daemon_details(Some("left")))));
    let json = render_status_json(
        Some(json!({"daemon": "running"})),
        &daemon,
        Some(&dual_display_snapshot()),
    )
    .unwrap();
    let windows = &json["windows"];
    assert_eq!(windows["displays"].as_array().unwrap().len(), 2);
    assert_eq!(windows["displays"][0]["display_id"], "left");
    assert_eq!(windows["displays"][1]["display_id"], "right");
    assert_eq!(windows["unowned_spaces"].as_array().unwrap().len(), 1);
    assert!(windows["unowned_spaces"][0]["display_id"].is_null());
    assert!(
        windows["unowned_spaces"][0]["windows"][0]["live_spaces"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn status_json_without_windows_keeps_the_existing_status_payload() {
    let daemon = DaemonStatus::Active(Ok(Box::new(daemon_details(Some("main")))));
    let json = render_status_json(
        Some(json!({"daemon": "running", "version": "0.5.0"})),
        &daemon,
        None,
    )
    .unwrap();
    assert!(json.get("windows").is_none());
    assert_eq!(json["daemon"], "running");
    assert_eq!(json["version"], "0.5.0");
}

#[test]
fn status_json_states_a_missing_or_failed_daemon_explicitly() {
    let not_running = render_status_json(None, &DaemonStatus::NotRunning, None).unwrap();
    assert_eq!(not_running["daemon"], "notRunning");

    let failed = render_status_json(
        None,
        &DaemonStatus::Active(Err("socket timeout".into())),
        None,
    )
    .unwrap();
    assert_eq!(failed["daemon"], "running");
    assert_eq!(failed["statusError"], "socket timeout");
}
