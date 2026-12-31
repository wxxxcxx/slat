use super::*;
use crate::restore_probes::{
    probe_socket_path, send_probe_rpc, spawn_focus_display_probe_daemon, wait_for_child_exit,
    wait_for_live_socket, wait_for_log_stage,
};

pub(super) fn probe_focus_display(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
) -> Result<ProbeOutcome, ProbeFailure> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("focus-display inventory: {error}")))?;
    let Some(source) = displays.iter().find(|display| display.is_active).cloned() else {
        return Ok(ProbeOutcome::Skipped(
            "focusDisplay requires an active display".into(),
        ));
    };
    let Some(target) = displays.iter().find(|display| !display.is_active).cloned() else {
        return Ok(ProbeOutcome::Skipped(
            "focusDisplay requires a second display".into(),
        ));
    };
    let Some(source_space) = source.current_space else {
        return Ok(ProbeOutcome::Skipped(
            "focusDisplay source display has no current Space".into(),
        ));
    };
    let Some(target_space) = target.current_space else {
        return Ok(ProbeOutcome::Skipped(
            "focusDisplay target display has no current Space".into(),
        ));
    };
    if ordinary_space_count(&source) < 2 || ordinary_space_count(&target) < 2 {
        return Ok(ProbeOutcome::Skipped(
            "focusDisplay requires two ordinary Spaces on both displays".into(),
        ));
    }
    let Some((source_window, target_window)) =
        window_ids.first().copied().zip(window_ids.get(1).copied())
    else {
        return Err(ProbeFailure::Failed(
            "focusDisplay requires two helper windows".into(),
        ));
    };

    let direction = [
        FocusDirection::Left,
        FocusDirection::Right,
        FocusDirection::Up,
        FocusDirection::Down,
    ]
    .into_iter()
    .find(|direction| {
        slat_platform_api::legacy::adjacent_display(&displays, &source.id, *direction)
            .is_some_and(|display| display.id == target.id)
    })
    .ok_or_else(|| {
        ProbeFailure::Failed("focusDisplay displays have no resolvable direction".into())
    })?;

    let source_original_frame = desktop
        .live_window(source_window)
        .ok()
        .flatten()
        .and_then(|window| window.frame);
    let target_original_frame = desktop
        .live_window(target_window)
        .ok()
        .flatten()
        .and_then(|window| window.frame);
    let writer = SystemWindowWriter::new();
    let source_frame = center_frame(source.visible_frame, 520.0, 360.0);
    let target_frame = center_frame(target.visible_frame, 520.0, 360.0);
    writer
        .write(source_window, WriteIntent::place(source_frame, false))
        .and_then(|_| writer.write(target_window, WriteIntent::place(target_frame, false)))
        .and_then(|_| writer.raise(source_window))
        .and_then(|_| writer.activate(source_window))
        .map_err(|error| ProbeFailure::Failed(format!("prepare display helpers: {error}")))?;
    wait_for_onscreen_helper(desktop, source_window)?;
    wait_for_onscreen_helper(desktop, target_window)?;
    wait_for_window_space(desktop, target_window, target_space)?;

    let daemon = std::env::var_os("SLAT_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SLAT_RUST_DAEMON_PATH is not set".into()))?;
    let probe_root = root.join("focus-display");
    fs::create_dir_all(&probe_root)
        .map_err(|error| format!("create focus display dir: {error}"))?;
    let socket = probe_socket_path("focus-display");
    let mut child = spawn_focus_display_probe_daemon(
        &daemon,
        &[source_window, target_window],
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

        let target_focus =
            send_focus_display_direction_rpc(&socket, "focus-target-direction", direction)?;
        require_outcome(
            &target_focus,
            "focused",
            "focusDisplay target by direction",
            &probe_root.join("daemon.log"),
        )?;
        let direction_window =
            wait_for_focused_window_in_space(desktop, target_space, "direction activation")?;
        wait_for_engine_focus(&socket, direction_window, "direction activation")?;

        let source_focus = send_focus_display_rpc(&socket, "focus-source", &source.id)?;
        require_outcome(
            &source_focus,
            "focused",
            "focusDisplay source by id",
            &probe_root.join("daemon.log"),
        )?;

        let target_focus = send_focus_display_rpc(&socket, "focus-target", &target.id)?;
        require_outcome(
            &target_focus,
            "focused",
            "focusDisplay target by id",
            &probe_root.join("daemon.log"),
        )?;
        let exact_window =
            wait_for_focused_window_in_space(desktop, target_space, "exact-id activation")?;
        wait_for_engine_focus(&socket, exact_window, "exact-id activation")?;

        probe_log!(
            "focus_display=passed source:{} target:{} source_space:{} target_space:{} direction:{} focused:{}",
            source.id.0,
            target.id.0,
            source_space.0,
            target_space.0,
            direction.as_str(),
            exact_window.0
        );
        Ok(())
    })();

    let _ = send_probe_rpc(
        &socket,
        r#"{"id":"focus-display-quit","method":"quit"}"#,
        Duration::from_secs(12),
    );
    let _ = wait_for_child_exit(&mut child, Duration::from_secs(8));
    if child.try_wait().ok().flatten().is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let _ = writer.write(
        target_window,
        WriteIntent::place(target_original_frame.unwrap_or(target_frame), false),
    );
    let _ = writer.write(
        source_window,
        WriteIntent::place(source_original_frame.unwrap_or(source_frame), false),
    );
    let _ = fs::remove_file(&socket);
    result.map(|_| ProbeOutcome::Passed)
}

fn send_focus_display_rpc(
    socket: &Path,
    id: &str,
    display_id: &slat_platform_api::legacy::DisplayId,
) -> Result<String, ProbeFailure> {
    send_probe_rpc(
        socket,
        &format!(
            r#"{{"id":"{id}","method":"focusDisplay","params":{{"displayId":"{}"}}}}"#,
            display_id.0
        ),
        Duration::from_secs(8),
    )
}

fn send_focus_display_direction_rpc(
    socket: &Path,
    id: &str,
    direction: FocusDirection,
) -> Result<String, ProbeFailure> {
    send_probe_rpc(
        socket,
        &format!(
            r#"{{"id":"{id}","method":"focusDisplay","params":{{"direction":"{}"}}}}"#,
            direction.as_str()
        ),
        Duration::from_secs(12),
    )
}

fn require_outcome(
    response: &str,
    outcome: &str,
    label: &str,
    daemon_log: &Path,
) -> Result<(), ProbeFailure> {
    if response.contains(r#""success":true"#)
        && response.contains(&format!(r#""outcome":"{outcome}""#))
    {
        Ok(())
    } else {
        let log = fs::read_to_string(daemon_log).unwrap_or_default();
        Err(ProbeFailure::Failed(format!(
            "{label} returned unexpected response: {response}; daemon log: {log}"
        )))
    }
}

fn wait_for_focused_window_in_space(
    desktop: &SystemDesktop,
    expected_space: slat_platform_api::legacy::SpaceId,
    label: &str,
) -> Result<WindowId, ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(focused) = desktop
            .focused_window()
            .map_err(|error| ProbeFailure::Failed(format!("focused-window readback: {error}")))?
            && desktop
                .spaces_of_window(focused.id())
                .ok()
                .flatten()
                .is_some_and(|spaces| spaces.contains(&expected_space))
        {
            return Ok(focused.id());
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "{label} did not focus a window in Space #{}",
                expected_space.0
            )));
        }
        pump_main_loop(Duration::from_millis(50));
    }
}

fn wait_for_engine_focus(
    socket: &Path,
    window_id: WindowId,
    label: &str,
) -> Result<(), ProbeFailure> {
    let expected = format!(r#""focusedWindowID":"{}""#, window_id.0);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let status = send_probe_rpc(
            socket,
            r#"{"id":"focus-display-status","method":"status"}"#,
            Duration::from_secs(3),
        )?;
        if status.contains(&expected) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "{label} left daemon focus inconsistent with system focus #{}, status={status}",
                window_id.0
            )));
        }
        pump_main_loop(Duration::from_millis(50));
    }
}

fn wait_for_window_space(
    desktop: &SystemDesktop,
    window_id: WindowId,
    expected: slat_platform_api::legacy::SpaceId,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let observed = desktop
            .spaces_of_window(window_id)
            .map_err(|error| ProbeFailure::Failed(format!("window Space readback: {error}")))?
            .is_some_and(|spaces| spaces.contains(&expected));
        if observed {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "helper #{} did not join Space #{}",
                window_id.0, expected.0
            )));
        }
        pump_main_loop(Duration::from_millis(50));
    }
}

fn ordinary_space_count(display: &slat_platform_api::legacy::DisplayInfo) -> usize {
    display
        .spaces
        .as_ref()
        .map(|spaces| {
            spaces
                .iter()
                .filter(|space| space.kind == slat_platform_api::legacy::SpaceType::UserDesktop)
                .count()
        })
        .unwrap_or_default()
}

fn center_frame(visible: Rect, width: f64, height: f64) -> Rect {
    Rect::new(
        visible.origin.x + (visible.size.width - width) / 2.0,
        visible.origin.y + (visible.size.height - height) / 2.0,
        width,
        height,
    )
}
