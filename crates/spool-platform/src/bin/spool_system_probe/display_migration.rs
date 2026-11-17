use super::*;
use crate::restore_probes::{
    send_probe_rpc, spawn_probe_daemon_with_windows, wait_for_child_exit, wait_for_live_socket,
    wait_for_log_stage,
};

pub(super) fn probe_container_display_move(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
) -> Result<ProbeOutcome, ProbeFailure> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    let Some(source_display) = displays.iter().find(|display| display.is_active) else {
        return Ok(ProbeOutcome::Skipped(
            "container display move requires an active display".into(),
        ));
    };
    let Some(target_display) = displays.iter().find(|display| {
        !display.is_active
            && display.current_space.is_some_and(|space| {
                display.spaces.as_ref().is_some_and(|spaces| {
                    spaces.iter().any(|candidate| {
                        candidate.id == space
                            && candidate.kind == spool_domain::SpaceType::UserDesktop
                    })
                })
            })
    }) else {
        return Ok(ProbeOutcome::Skipped(
            "container display move requires a second display with a user Space".into(),
        ));
    };
    let Some(source_space) = source_display.current_space else {
        return Ok(ProbeOutcome::Skipped(
            "source display has no current Space".into(),
        ));
    };
    let Some(target_space) = target_display.current_space else {
        return Ok(ProbeOutcome::Skipped(
            "target display has no current Space".into(),
        ));
    };
    let Some(window_id) = window_ids.first().copied() else {
        return Err(ProbeFailure::Failed(
            "container display move requires a helper window".into(),
        ));
    };
    let daemon = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let original_frame = desktop
        .live_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("source floating frame: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("source floating frame is unreadable".into()))?;
    let expected_frame = translated_floating_frame(
        original_frame,
        source_display.visible_frame,
        target_display.visible_frame,
    );
    let probe_root = root.join("container-display-move");
    fs::create_dir_all(&probe_root)
        .map_err(|error| format!("create container display move dir: {error}"))?;
    let socket = PathBuf::from(format!(
        "/tmp/spool-display-move-{}-{}.sock",
        std::process::id(),
        now_nanos()
    ));
    let mut child = spawn_probe_daemon_with_windows(
        &daemon,
        &window_ids[..window_ids.len().min(2)],
        &probe_root,
        &socket,
    )?;

    let result = (|| -> Result<(), ProbeFailure> {
        wait_for_live_socket(&socket, Duration::from_secs(5))?;
        wait_for_log_stage(
            &probe_root.join("daemon.log"),
            "run_loop_enter",
            Duration::from_secs(3),
        )?;
        let toggle = send_probe_rpc(
            &socket,
            r#"{"id":"display-move-floating","method":"toggleFloating"}"#,
            Duration::from_secs(5),
        )?;
        if !toggle.contains(r#""success":true"#) || !toggle.contains(r#""layer":"floating""#) {
            return Err(ProbeFailure::Failed(format!(
                "container display move could not float the focused helper: {toggle}"
            )));
        }
        let moved = send_probe_rpc(
            &socket,
            r#"{"id":"display-move-right","method":"moveContainerToDisplay","params":{"direction":"right","follow":"true"}}"#,
            Duration::from_secs(8),
        )?;
        if !moved.contains(r#""success":true"#) || !moved.contains(r#""outcome":"moved""#) {
            return Err(ProbeFailure::Failed(format!(
                "moveContainerToDisplay did not report moved: {moved}"
            )));
        }
        wait_for_window_space(desktop, window_id, target_space)?;
        let after = desktop
            .live_window(window_id)
            .map_err(|error| ProbeFailure::Failed(format!("target floating frame: {error}")))?
            .and_then(|window| window.frame)
            .ok_or_else(|| ProbeFailure::Failed("target floating frame is unreadable".into()))?;
        if !FloatingGeometry::rects_equal(after, expected_frame) {
            return Err(ProbeFailure::Failed(format!(
                "floating geometry did not preserve relative position: expected={expected_frame:?} actual={after:?}"
            )));
        }
        let status = send_probe_rpc(
            &socket,
            r#"{"id":"display-move-status","method":"status"}"#,
            Duration::from_secs(3),
        )?;
        let expected_focus = format!(r#""focusedWindowID":"{}""#, window_id.0);
        if !status.contains(&expected_focus) {
            return Err(ProbeFailure::Failed(format!(
                "follow did not focus the moved floating container: {status}"
            )));
        }
        let tree = send_probe_rpc(
            &socket,
            r#"{"id":"display-move-tree","method":"tree"}"#,
            Duration::from_secs(3),
        )?;
        let expected_container = format!(r#""containerId":"f:{}""#, window_id.0);
        if !tree.contains(&expected_container) {
            return Err(ProbeFailure::Failed(format!(
                "target Space did not retain a Floating Container: {tree}"
            )));
        }
        let restored = send_probe_rpc(
            &socket,
            r#"{"id":"display-move-left","method":"moveContainerToDisplay","params":{"direction":"left","follow":"true"}}"#,
            Duration::from_secs(8),
        )?;
        if !restored.contains(r#""success":true"#) || !restored.contains(r#""outcome":"moved""#) {
            return Err(ProbeFailure::Failed(format!(
                "moveContainerToDisplay did not restore the helper: {restored}"
            )));
        }
        wait_for_window_space(desktop, window_id, source_space)?;
        probe_log!(
            "container_display_move=passed window:{} source:{} target:{} frame:{:.0}x{:.0} at {:.0},{:.0}",
            window_id.0,
            source_space.0,
            target_space.0,
            after.size.width,
            after.size.height,
            after.origin.x,
            after.origin.y
        );
        Ok(())
    })();

    let _ = send_probe_rpc(
        &socket,
        r#"{"id":"display-move-quit","method":"quit"}"#,
        Duration::from_secs(12),
    );
    let _ = wait_for_child_exit(&mut child, Duration::from_secs(8));
    if child.try_wait().ok().flatten().is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let _ = desktop.move_windows_to_space(&[window_id], source_space);
    let _ = SystemWindowWriter::new().place(window_id, original_frame, false);
    result.map(|_| ProbeOutcome::Passed)
}

fn wait_for_window_space(
    desktop: &SystemDesktop,
    window_id: WindowId,
    expected: spool_domain::SpaceId,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let spaces = desktop
            .spaces_of_window(window_id)
            .map_err(|error| ProbeFailure::Failed(format!("window Space readback: {error}")))?;
        if spaces
            .as_ref()
            .is_some_and(|spaces| spaces.contains(&expected))
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "window #{} did not enter Space #{}: {spaces:?}",
                window_id.0, expected.0
            )));
        }
        pump_main_loop(Duration::from_millis(50));
    }
}

fn translated_floating_frame(frame: Rect, old: Rect, new: Rect) -> Rect {
    let center_x = frame.origin.x + frame.size.width / 2.0;
    let center_y = frame.origin.y + frame.size.height / 2.0;
    let rel_x = (center_x - old.origin.x) / old.size.width;
    let rel_y = (center_y - old.origin.y) / old.size.height;
    let mut x = new.origin.x + rel_x * new.size.width - frame.size.width / 2.0;
    let mut y = new.origin.y + rel_y * new.size.height - frame.size.height / 2.0;
    x = if frame.size.width >= new.size.width {
        new.origin.x
    } else {
        x.clamp(
            new.origin.x,
            new.origin.x + new.size.width - frame.size.width,
        )
    };
    y = if frame.size.height >= new.size.height {
        new.origin.y
    } else {
        y.clamp(
            new.origin.y,
            new.origin.y + new.size.height - frame.size.height,
        )
    };
    Rect::new(x, y, frame.size.width, frame.size.height)
}
