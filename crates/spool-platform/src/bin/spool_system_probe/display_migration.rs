use super::*;
use crate::interaction_probes::wait_for_daemon_responsive;
use crate::restore_probes::{
    send_probe_rpc, spawn_probe_daemon_with_windows, wait_for_child_exit, wait_for_live_socket,
    wait_for_log_stage,
};

const DISPLAY_DIRECTIONS: [FocusDirection; 4] = [
    FocusDirection::Left,
    FocusDirection::Right,
    FocusDirection::Up,
    FocusDirection::Down,
];

#[derive(Clone, Copy)]
enum DisplayMoveTarget<'a> {
    Direction(FocusDirection),
    Id(&'a spool_domain::DisplayId),
}

struct FloatingDisplayMoveCycle<'a> {
    label: &'a str,
    target_request_id: &'a str,
    restore_request_id: &'a str,
    target: DisplayMoveTarget<'a>,
    restore_target: DisplayMoveTarget<'a>,
    source_space: spool_domain::SpaceId,
    target_space: spool_domain::SpaceId,
    verify_original_restore: Option<Rect>,
}

pub(super) fn probe_container_display_move(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
) -> Result<ProbeOutcome, ProbeFailure> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    let Some(source_display) = displays.iter().find(|display| display.is_active).cloned() else {
        return Ok(ProbeOutcome::Skipped(
            "container display move requires an active display".into(),
        ));
    };
    let Some(target_display) = displays
        .iter()
        .filter(|display| {
            !display.is_active
                && display.current_space.is_some_and(|space| {
                    display.spaces.as_ref().is_some_and(|spaces| {
                        spaces.iter().any(|candidate| {
                            candidate.id == space
                                && candidate.kind == spool_domain::SpaceType::UserDesktop
                        })
                    })
                })
        })
        .find(|display| {
            display_move_directions(&displays, &source_display.id, &display.id).is_some()
        })
        .cloned()
    else {
        return Ok(ProbeOutcome::Skipped(
            "container display move requires a directionally adjacent second display with a user Space"
                .into(),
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
    if source_space == target_space {
        return Ok(ProbeOutcome::Skipped(
            "container display move requires distinct source and target Spaces".into(),
        ));
    }
    let Some((direction, restore_direction)) =
        display_move_directions(&displays, &source_display.id, &target_display.id)
    else {
        return Ok(ProbeOutcome::Skipped(
            "container display move displays have no resolvable direction".into(),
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
    let pre_daemon_frame = desktop
        .live_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("source floating frame: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("source floating frame is unreadable".into()))?;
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
        wait_for_daemon_responsive(&socket, Duration::from_secs(5))?;
        let floating_baseline_frame =
            read_floating_frame(desktop, window_id, "daemon-stabilized baseline")?;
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

        run_floating_display_move_cycle(
            desktop,
            &socket,
            window_id,
            &source_display,
            &target_display,
            &probe_root.join("daemon.log"),
            FloatingDisplayMoveCycle {
                label: "direction",
                target_request_id: "display-move-direction-target",
                restore_request_id: "display-move-direction-restore",
                target: DisplayMoveTarget::Direction(direction),
                restore_target: DisplayMoveTarget::Direction(restore_direction),
                source_space,
                target_space,
                verify_original_restore: Some(floating_baseline_frame),
            },
        )?;
        let exact_target_expected = run_floating_display_move_cycle(
            desktop,
            &socket,
            window_id,
            &source_display,
            &target_display,
            &probe_root.join("daemon.log"),
            FloatingDisplayMoveCycle {
                label: "exact-display",
                target_request_id: "display-move-exact-target",
                restore_request_id: "display-move-exact-restore",
                target: DisplayMoveTarget::Id(&target_display.id),
                restore_target: DisplayMoveTarget::Id(&source_display.id),
                source_space,
                target_space,
                verify_original_restore: Some(floating_baseline_frame),
            },
        )?;

        verify_floating_container(&socket, source_space, window_id, "exact-display restore")?;

        probe_log!(
            "container_display_move=passed window:{} source:{} target:{} direction:{} restore_direction:{} exact_display:{} real_focus:verified frame:{:.0}x{:.0} at {:.0},{:.0}",
            window_id.0,
            source_space.0,
            target_space.0,
            direction.as_str(),
            restore_direction.as_str(),
            target_display.id.0,
            exact_target_expected.size.width,
            exact_target_expected.size.height,
            exact_target_expected.origin.x,
            exact_target_expected.origin.y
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
    let _ = SystemWindowWriter::new().place(window_id, pre_daemon_frame, false);
    result.map(|_| ProbeOutcome::Passed)
}

fn display_move_parameters(target: DisplayMoveTarget<'_>, follow: bool) -> serde_json::Value {
    match target {
        DisplayMoveTarget::Direction(direction) => serde_json::json!({
            "direction": direction.as_str(),
            "follow": follow.to_string(),
        }),
        DisplayMoveTarget::Id(display_id) => serde_json::json!({
            "displayId": display_id.0,
            "follow": follow.to_string(),
        }),
    }
}

fn send_display_move_rpc(
    socket: &Path,
    id: &str,
    target: DisplayMoveTarget<'_>,
    follow: bool,
) -> Result<String, ProbeFailure> {
    let params = display_move_parameters(target, follow);
    let request = serde_json::json!({
        "id": id,
        "method": "moveContainerToDisplay",
        "params": params,
    });
    send_probe_rpc(socket, &request.to_string(), Duration::from_secs(12))
}

fn require_moved(response: &str, label: &str, daemon_log: &Path) -> Result<(), ProbeFailure> {
    let value: serde_json::Value = serde_json::from_str(response).map_err(|error| {
        ProbeFailure::Failed(format!(
            "{label} returned malformed RPC JSON: {error}: {response}"
        ))
    })?;
    if value["success"].as_bool() == Some(true)
        && value["data"]["outcome"].as_str() == Some("moved")
    {
        return Ok(());
    }
    let log = fs::read_to_string(daemon_log).unwrap_or_default();
    Err(ProbeFailure::Failed(format!(
        "{label} returned unexpected response: {response}; daemon log: {log}"
    )))
}

fn run_floating_display_move_cycle(
    desktop: &SystemDesktop,
    socket: &Path,
    window_id: WindowId,
    source_display: &spool_domain::DisplayInfo,
    target_display: &spool_domain::DisplayInfo,
    daemon_log: &Path,
    cycle: FloatingDisplayMoveCycle<'_>,
) -> Result<Rect, ProbeFailure> {
    let target_label = format!("{} target", cycle.label);
    let target_frame = read_floating_frame(desktop, window_id, &target_label)?;
    let expected_target_frame = translated_floating_frame(
        target_frame,
        source_display.visible_frame,
        target_display.visible_frame,
    );
    let moved = send_display_move_rpc(socket, cycle.target_request_id, cycle.target, true)?;
    require_moved(&moved, &target_label, daemon_log)?;
    let follow_label = format!("{target_label} follow");
    wait_for_follow_agreement(
        desktop,
        socket,
        window_id,
        cycle.target_space,
        &follow_label,
    )?;
    wait_for_floating_frame(
        desktop,
        window_id,
        expected_target_frame,
        &format!("{target_label} geometry"),
    )?;
    verify_floating_container(socket, cycle.target_space, window_id, &target_label)?;

    let restore_label = format!("{} restore", cycle.label);
    let restore_frame = read_floating_frame(desktop, window_id, &restore_label)?;
    let expected_restore_frame = translated_floating_frame(
        restore_frame,
        target_display.visible_frame,
        source_display.visible_frame,
    );
    let restored =
        send_display_move_rpc(socket, cycle.restore_request_id, cycle.restore_target, true)?;
    require_moved(&restored, &restore_label, daemon_log)?;
    let restore_follow_label = format!("{restore_label} follow");
    wait_for_follow_agreement(
        desktop,
        socket,
        window_id,
        cycle.source_space,
        &restore_follow_label,
    )?;
    let expected_return_frame = cycle
        .verify_original_restore
        .unwrap_or(expected_restore_frame);
    wait_for_floating_frame(
        desktop,
        window_id,
        expected_return_frame,
        &format!("{restore_label} geometry"),
    )?;
    verify_floating_container(socket, cycle.source_space, window_id, &restore_label)?;
    Ok(expected_target_frame)
}

fn wait_for_follow_agreement(
    desktop: &SystemDesktop,
    socket: &Path,
    window_id: WindowId,
    expected_space: spool_domain::SpaceId,
    label: &str,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let expected_id = window_id.0.to_string();
    loop {
        let actual_focus = desktop
            .focused_window()
            .map_err(|error| ProbeFailure::Failed(format!("{label} AX focus readback: {error}")))?
            .map(|window| window.id());
        let spaces = desktop
            .spaces_of_window(window_id)
            .map_err(|error| ProbeFailure::Failed(format!("window Space readback: {error}")))?;
        let status = send_probe_rpc(
            socket,
            r#"{"id":"display-move-status","method":"status"}"#,
            Duration::from_secs(3),
        )?;
        let status_value: serde_json::Value = serde_json::from_str(&status).map_err(|error| {
            ProbeFailure::Failed(format!(
                "{label} status returned malformed RPC JSON: {error}"
            ))
        })?;
        let daemon_focus = status_value["data"]["focusedWindowID"].as_str();
        let in_expected_space = spaces
            .as_ref()
            .is_some_and(|spaces| spaces.contains(&expected_space));
        if actual_focus == Some(window_id)
            && in_expected_space
            && daemon_focus == Some(expected_id.as_str())
        {
            probe_log!(
                "container_display_move_follow=passed label:{} window:{} space:{} ax_focus:{} daemon_focus:{}",
                label,
                window_id.0,
                expected_space.0,
                window_id.0,
                expected_id
            );
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "{label} did not agree on focus: expected window #{} in Space #{}, actual AX focus={actual_focus:?}, membership={spaces:?}, daemon status={status}",
                window_id.0, expected_space.0
            )));
        }
        pump_main_loop(Duration::from_millis(50));
    }
}

fn wait_for_floating_frame(
    desktop: &SystemDesktop,
    window_id: WindowId,
    expected: Rect,
    label: &str,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let observed = desktop
            .live_window(window_id)
            .map_err(|error| ProbeFailure::Failed(format!("{label} frame readback: {error}")))?
            .and_then(|window| window.frame);
        if observed
            .is_some_and(|frame| floating_frames_match_with_accessibility_rounding(frame, expected))
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "{label} did not preserve relative geometry: expected={expected:?} actual={observed:?}"
            )));
        }
        pump_main_loop(Duration::from_millis(50));
    }
}

fn read_floating_frame(
    desktop: &SystemDesktop,
    window_id: WindowId,
    label: &str,
) -> Result<Rect, ProbeFailure> {
    desktop
        .live_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("{label} frame readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} frame is unreadable")))
}

fn verify_floating_container(
    socket: &Path,
    expected_space: spool_domain::SpaceId,
    window_id: WindowId,
    label: &str,
) -> Result<(), ProbeFailure> {
    let response = send_probe_rpc(
        socket,
        r#"{"id":"display-move-tree","method":"tree"}"#,
        Duration::from_secs(3),
    )?;
    let value: serde_json::Value = serde_json::from_str(&response).map_err(|error| {
        ProbeFailure::Failed(format!(
            "{label} tree returned malformed RPC JSON: {error}: {response}"
        ))
    })?;
    if value["success"].as_bool() != Some(true) {
        return Err(ProbeFailure::Failed(format!(
            "{label} tree RPC failed: {response}"
        )));
    }
    let spaces = value["data"]["spaces"]
        .as_array()
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} tree has no spaces: {response}")))?;
    let space_id = expected_space.0.to_string();
    let target = spaces
        .iter()
        .find(|space| space["spaceId"].as_str() == Some(space_id.as_str()))
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "{label} tree does not contain Space #{}: {response}",
                expected_space.0
            ))
        })?;
    let expected_container = format!("f:{}", window_id.0);
    let floating = target["floating"].as_array().is_some_and(|containers| {
        containers.iter().any(|container| {
            container["containerId"].as_str() == Some(expected_container.as_str())
                && container["focused"].as_bool() == Some(true)
        })
    });
    let in_tree = json_contains_window_id(&target["tree"], &window_id.0.to_string());
    let current = target["current"].as_bool() == Some(true);
    if !floating || in_tree || !current {
        return Err(ProbeFailure::Failed(format!(
            "{label} did not leave the focused Floating Container current in Space #{}: {response}",
            expected_space.0
        )));
    }
    Ok(())
}

fn json_contains_window_id(value: &serde_json::Value, window_id: &str) -> bool {
    match value {
        serde_json::Value::Object(object) => object.iter().any(|(key, value)| {
            (key == "windowId" && value.as_str() == Some(window_id))
                || json_contains_window_id(value, window_id)
        }),
        serde_json::Value::Array(values) => values
            .iter()
            .any(|value| json_contains_window_id(value, window_id)),
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::String(_) => false,
    }
}

fn display_move_directions(
    displays: &[spool_domain::DisplayInfo],
    source: &spool_domain::DisplayId,
    target: &spool_domain::DisplayId,
) -> Option<(FocusDirection, FocusDirection)> {
    let direction_to = DISPLAY_DIRECTIONS.into_iter().find(|direction| {
        spool_domain::adjacent_display(displays, source, *direction)
            .is_some_and(|display| &display.id == target)
    })?;
    let direction_back = DISPLAY_DIRECTIONS.into_iter().find(|direction| {
        spool_domain::adjacent_display(displays, target, *direction)
            .is_some_and(|display| &display.id == source)
    })?;
    Some((direction_to, direction_back))
}

fn floating_frames_match_with_accessibility_rounding(observed: Rect, expected: Rect) -> bool {
    const ACCESSIBILITY_ROUNDING_TOLERANCE: f64 = 1.0;
    (observed.origin.x - expected.origin.x).abs() <= ACCESSIBILITY_ROUNDING_TOLERANCE
        && (observed.origin.y - expected.origin.y).abs() <= ACCESSIBILITY_ROUNDING_TOLERANCE
        && (observed.size.width - expected.size.width).abs() <= ACCESSIBILITY_ROUNDING_TOLERANCE
        && (observed.size.height - expected.size.height).abs() <= ACCESSIBILITY_ROUNDING_TOLERANCE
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

#[cfg(test)]
mod tests {
    use super::*;

    fn display(id: &str, x: f64, y: f64) -> spool_domain::DisplayInfo {
        spool_domain::DisplayInfo {
            id: spool_domain::DisplayId(id.into()),
            frame: Rect::new(x, y, 1000.0, 800.0),
            visible_frame: Rect::new(x, y + 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![spool_domain::SpaceInfo {
                id: spool_domain::SpaceId(1),
                kind: spool_domain::SpaceType::UserDesktop,
            }]),
            current_space: Some(spool_domain::SpaceId(1)),
            name: id.into(),
            is_active: id == "source",
        }
    }

    #[test]
    fn accessibility_rounding_tolerance_is_explicit_to_the_probe() {
        let expected = Rect::new(10.0, 20.0, 100.0, 200.0);
        let one_point = Rect::new(11.0, 20.0, 100.0, 200.0);
        let beyond_rounding = Rect::new(11.01, 20.0, 100.0, 200.0);

        assert!(!FloatingGeometry::rects_equal(expected, one_point));
        assert!(floating_frames_match_with_accessibility_rounding(
            expected, one_point
        ));
        assert!(!floating_frames_match_with_accessibility_rounding(
            expected,
            beyond_rounding
        ));
    }

    #[test]
    fn display_move_parameters_preserve_direction_and_exact_display_id() {
        assert_eq!(
            display_move_parameters(DisplayMoveTarget::Direction(FocusDirection::Right), true),
            serde_json::json!({"direction": "right", "follow": "true"})
        );
        let display_id = spool_domain::DisplayId("exact-target".into());
        assert_eq!(
            display_move_parameters(DisplayMoveTarget::Id(&display_id), false),
            serde_json::json!({"displayId": "exact-target", "follow": "false"})
        );
    }

    #[test]
    fn display_move_directions_follow_the_actual_display_rectangles() {
        let displays = vec![
            display("source", 0.0, 800.0),
            display("above", 0.0, 0.0),
            display("right", 1000.0, 800.0),
        ];

        assert_eq!(
            display_move_directions(
                &displays,
                &spool_domain::DisplayId("source".into()),
                &spool_domain::DisplayId("above".into()),
            ),
            Some((FocusDirection::Up, FocusDirection::Down))
        );
        assert_eq!(
            display_move_directions(
                &displays,
                &spool_domain::DisplayId("source".into()),
                &spool_domain::DisplayId("right".into()),
            ),
            Some((FocusDirection::Right, FocusDirection::Left))
        );
    }
}
