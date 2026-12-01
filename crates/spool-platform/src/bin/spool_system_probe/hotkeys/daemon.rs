use super::session::post_probe_hotkey;
use crate::restore_probes::{
    send_probe_rpc, wait_for_child_exit, wait_for_live_socket, wait_for_log_stage,
};
use crate::*;

pub(super) fn probe_daemon_only_hotkeys(root: &Path) -> Result<(), ProbeFailure> {
    let daemon = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let probe_root = root.join("hotkey-daemon");
    fs::create_dir_all(&probe_root)
        .map_err(|error| format!("create hotkey daemon probe dir: {error}"))?;
    let config_path = probe_root.join("config.toml");
    fs::write(
        &config_path,
        r#"keys = [
  { chord = "ctrl+alt+grave", action = "toggleTiling" },
  { chord = "ctrl+alt+minus", action = "reconcile" },
  { chord = "ctrl+alt+equal", action = "focusLeft" },
  { chord = "ctrl+alt+rightbracket", action = "quit" },
]
"#,
    )
    .map_err(|error| format!("write hotkey daemon config: {error}"))?;
    let socket = PathBuf::from(format!(
        "/tmp/spool-t24-daemon-only-{}-{}.sock",
        std::process::id(),
        now_nanos()
    ));
    let log_path = probe_root.join("daemon.log");
    let output_path = probe_root.join("daemon.out");
    let output = fs::File::create(&output_path)
        .map_err(|error| format!("create hotkey daemon output: {error}"))?;
    let error_output = output
        .try_clone()
        .map_err(|error| format!("clone hotkey daemon output: {error}"))?;
    let mut child = Command::new(&daemon)
        .arg("run")
        .env("SPOOL_SOCKET_PATH", &socket)
        .env("SPOOL_DAEMON_LOG", &log_path)
        .env("SPOOL_CONFIG_PATH", &config_path)
        .env("SPOOL_E2E_EMPTY_DESKTOP", "1")
        .stdin(std::process::Stdio::null())
        .stdout(output)
        .stderr(error_output)
        .spawn()
        .map_err(|error| format!("spawn daemon-only hotkey probe: {error}"))?;

    if let Err(error) = wait_for_live_socket(&socket, Duration::from_secs(5))
        .and_then(|_| wait_for_log_stage(&log_path, "hotkeys_started", Duration::from_secs(3)))
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(ProbeFailure::Failed(format!(
            "{error:?}; daemon log: {}; daemon output: {}",
            fs::read_to_string(&log_path).unwrap_or_default(),
            fs::read_to_string(&output_path).unwrap_or_default()
        )));
    }
    let started_log = fs::read_to_string(&log_path).unwrap_or_default();
    if !started_log.contains(r#""tapCreated":true"#) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(ProbeFailure::Failed(format!(
            "daemon-only hotkey tap was not created: {started_log}"
        )));
    }

    let status_before = send_probe_rpc(
        &socket,
        r#"{"id":"hotkey-status-before","method":"status"}"#,
        Duration::from_secs(3),
    )?;
    if !status_before.contains(r#""tilingEnabled":true"#) {
        let _ = child.kill();
        return Err(ProbeFailure::Failed(format!(
            "daemon-only status before toggle was unexpected: {status_before}"
        )));
    }

    let exact_modifiers = ModifierSnapshot(ModifierSnapshot::CONTROL | ModifierSnapshot::OPTION);
    post_probe_hotkey(
        KeyChord::parse("ctrl+alt+grave").unwrap().key_code,
        exact_modifiers,
    )?;
    wait_for_log_substring(
        &log_path,
        r#""action":"toggleTiling""#,
        Duration::from_secs(3),
    )?;
    let status_after = send_probe_rpc(
        &socket,
        r#"{"id":"hotkey-status-after","method":"status"}"#,
        Duration::from_secs(3),
    )?;
    if !status_after.contains(r#""tilingEnabled":false"#) {
        let _ = child.kill();
        return Err(ProbeFailure::Failed(format!(
            "daemon-only toggle hotkey did not change engine state: {status_after}"
        )));
    }

    post_probe_hotkey(
        KeyChord::parse("ctrl+alt+minus").unwrap().key_code,
        exact_modifiers,
    )?;
    wait_for_log_substring(&log_path, r#""action":"reconcile""#, Duration::from_secs(3))?;
    post_probe_hotkey(
        KeyChord::parse("ctrl+alt+equal").unwrap().key_code,
        exact_modifiers,
    )?;
    wait_for_log_substring(&log_path, r#""action":"focusLeft""#, Duration::from_secs(3))?;

    post_probe_hotkey(
        KeyChord::parse("ctrl+alt+rightbracket").unwrap().key_code,
        exact_modifiers,
    )?;
    wait_for_child_exit(&mut child, Duration::from_secs(8))?;
    let final_log = fs::read_to_string(&log_path).unwrap_or_default();
    for needle in [
        r#""action":"quit""#,
        r#""reason":"hotkey_quit""#,
        r#""stage":"stopped""#,
    ] {
        if !final_log.contains(needle) {
            return Err(ProbeFailure::Failed(format!(
                "daemon-only hotkey log missing {needle}: {final_log}"
            )));
        }
    }
    probe_log!(
        "global_hotkey_daemon_only=app-absent toggle=pass reconcile=pass focus=pass quit=pass"
    );
    Ok(())
}
