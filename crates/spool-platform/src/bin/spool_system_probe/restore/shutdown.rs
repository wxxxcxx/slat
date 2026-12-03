use super::daemon::{
    probe_socket_path, send_probe_rpc, spawn_restore_daemon, wait_for_child_exit,
    wait_for_live_socket, wait_for_log_stage,
};
use crate::*;

pub(crate) fn probe_shutdown_restore_paths(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
) -> Result<(), ProbeFailure> {
    let daemon = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("shutdown display read: {error}")))?;
    let visible = displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
        .map(|display| display.visible_frame)
        .ok_or_else(|| ProbeFailure::Failed("no display for shutdown restore probe".into()))?;

    park_for_restore(desktop, window_ids[0], visible)?;
    let quit_root = root.join("daemon-quit");
    fs::create_dir_all(&quit_root).map_err(|error| format!("create quit probe dir: {error}"))?;
    let quit_socket = probe_socket_path("quit");
    let mut quit_child = spawn_restore_daemon(&daemon, window_ids[0], &quit_root, &quit_socket)?;
    if let Err(error) = wait_for_live_socket(&quit_socket, Duration::from_secs(5)) {
        let _ = quit_child.kill();
        let _ = quit_child.wait();
        let output = fs::read_to_string(quit_root.join("daemon.out")).unwrap_or_default();
        let log = fs::read_to_string(quit_root.join("daemon.log")).unwrap_or_default();
        return Err(ProbeFailure::Failed(format!(
            "{error:?}; daemon output: {output}; daemon log: {log}"
        )));
    }
    wait_for_log_stage(
        &quit_root.join("daemon.log"),
        "run_loop_enter",
        Duration::from_secs(3),
    )?;
    let quit_response = send_probe_rpc(
        &quit_socket,
        r#"{"id":"system-probe-quit","method":"quit"}"#,
        Duration::from_secs(12),
    )?;
    if !quit_response.contains(r#""success":true"#) || !quit_response.contains(r#""unrestored":0"#)
    {
        let _ = quit_child.kill();
        return Err(ProbeFailure::Failed(format!(
            "quit RPC did not report a completed restore: {quit_response}"
        )));
    }
    wait_for_child_exit(&mut quit_child, Duration::from_secs(8))?;
    assert_restore_log(&quit_root.join("daemon.log"), "quit_rpc", true)?;
    assert_restored_visible(desktop, window_ids[0], visible, "quit")?;

    park_for_restore(desktop, window_ids[1], visible)?;
    let signal_root = root.join("daemon-signal");
    fs::create_dir_all(&signal_root)
        .map_err(|error| format!("create signal probe dir: {error}"))?;
    let signal_socket = probe_socket_path("signal");
    let mut signal_child =
        spawn_restore_daemon(&daemon, window_ids[1], &signal_root, &signal_socket)?;
    if let Err(error) = wait_for_live_socket(&signal_socket, Duration::from_secs(5)) {
        let _ = signal_child.kill();
        let _ = signal_child.wait();
        let output = fs::read_to_string(signal_root.join("daemon.out")).unwrap_or_default();
        let log = fs::read_to_string(signal_root.join("daemon.log")).unwrap_or_default();
        return Err(ProbeFailure::Failed(format!(
            "{error:?}; daemon output: {output}; daemon log: {log}"
        )));
    }
    wait_for_log_stage(
        &signal_root.join("daemon.log"),
        "run_loop_enter",
        Duration::from_secs(3),
    )?;
    unsafe { libc::kill(signal_child.id() as i32, libc::SIGTERM) };
    wait_for_child_exit(&mut signal_child, Duration::from_secs(8))?;
    assert_restore_log(&signal_root.join("daemon.log"), "signal", false)?;
    assert_restored_visible(desktop, window_ids[1], visible, "signal")?;
    probe_log!("quit_signal_restore=quitRpc,signal exactly_once");
    Ok(())
}

fn assert_restore_log(path: &Path, reason: &str, expect_rpc: bool) -> Result<(), ProbeFailure> {
    let text = fs::read_to_string(path).map_err(|error| format!("read restore log: {error}"))?;
    for stage in [
        "shutdown_restore_started",
        "shutdown_restore_completed",
        "stopped",
    ] {
        let count = text.matches(&format!(r#""stage":"{stage}""#)).count();
        if count != 1 {
            return Err(ProbeFailure::Failed(format!(
                "shutdown stage {stage} ran {count} times: {text}"
            )));
        }
    }
    let started = text
        .find(r#""stage":"shutdown_restore_started""#)
        .expect("checked start stage");
    let completed = text
        .find(r#""stage":"shutdown_restore_completed""#)
        .expect("checked completion stage");
    let stopped = text
        .find(r#""stage":"stopped""#)
        .expect("checked stopped stage");
    if !(started < completed && completed < stopped && text.contains(reason)) {
        return Err(ProbeFailure::Failed(format!(
            "shutdown restore ordering/reason mismatch: {text}"
        )));
    }
    let rpc_answered = text.matches(r#""stage":"rpc_answered""#).count();
    if expect_rpc {
        let answered = text
            .find(r#""stage":"rpc_answered""#)
            .ok_or_else(|| ProbeFailure::Failed("quit log omitted RPC response".into()))?;
        if !(completed < answered && answered < stopped) {
            return Err(ProbeFailure::Failed(
                "quit response was not written after restore completed".into(),
            ));
        }
        if rpc_answered != 1 {
            return Err(ProbeFailure::Failed(format!(
                "quit response was written {rpc_answered} times"
            )));
        }
    } else if rpc_answered != 0 {
        return Err(ProbeFailure::Failed(
            "signal shutdown wrote an RPC response".into(),
        ));
    }
    Ok(())
}

pub(super) fn park_for_restore(
    desktop: &SystemDesktop,
    window_id: WindowId,
    visible: Rect,
) -> Result<(), ProbeFailure> {
    let offscreen = Rect::new(
        visible.origin.x + visible.size.width - 1.0,
        visible.origin.y + visible.size.height / 2.0 - 300.0,
        600.0,
        600.0,
    );
    retry_ax_action(desktop, window_id, "park shutdown helper", || {
        SystemWindowWriter::new().write(window_id, WriteIntent::park(offscreen))
    })?;
    // Judge the parked placement from the window's own live frame. The shared
    // snapshot generation is retired by every write this probe issues, so
    // waiting for it here would report a parked window as unreadable.
    wait_for_live_frame(desktop, window_id, "shutdown park readback", |frame| {
        is_offscreen(frame, &[visible])
    })?;
    Ok(())
}

fn assert_restored_visible(
    desktop: &SystemDesktop,
    window_id: WindowId,
    visible: Rect,
    label: &str,
) -> Result<(), ProbeFailure> {
    let frame = live_frame(desktop, window_id, &format!("{label} restore readback"))?;
    if !frame_is_visible(frame, &[visible]) {
        return Err(ProbeFailure::Failed(format!(
            "{label} left helper offscreen: {frame:?}"
        )));
    }
    probe_log!(
        "shutdown_restore={label} window:{} frame:{:.0}x{:.0} at {:.0},{:.0}",
        window_id.0,
        frame.size.width,
        frame.size.height,
        frame.origin.x,
        frame.origin.y
    );
    Ok(())
}
