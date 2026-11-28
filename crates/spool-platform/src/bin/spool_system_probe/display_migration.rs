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

struct TiledDisplayMoveCycle<'a> {
    label: &'a str,
    target_request_id: &'a str,
    restore_request_id: &'a str,
    target: DisplayMoveTarget<'a>,
    restore_target: DisplayMoveTarget<'a>,
    source_display: &'a spool_domain::DisplayInfo,
    target_display: &'a spool_domain::DisplayInfo,
    daemon_log: &'a Path,
    source_space: spool_domain::SpaceId,
    target_space: spool_domain::SpaceId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DaemonWindowSnapshot {
    focused_window_id: String,
    tiled_window_count: usize,
    floating_window_count: usize,
}

struct FloatingRejectionState {
    frame: Rect,
    membership: Vec<spool_domain::SpaceId>,
    ax_focus: WindowId,
    daemon_windows: DaemonWindowSnapshot,
    tree: serde_json::Value,
    display_spaces: Vec<(spool_domain::DisplayId, Option<spool_domain::SpaceId>)>,
}

#[derive(Clone, Copy)]
enum DisplayMoveProbeMode {
    Tiled,
    FloatingRejection,
}

pub(super) fn probe_container_display_move(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
) -> Result<ProbeOutcome, ProbeFailure> {
    probe_display_move(desktop, window_ids, root, DisplayMoveProbeMode::Tiled)
}

pub(super) fn probe_floating_display_move_rejection(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
) -> Result<ProbeOutcome, ProbeFailure> {
    probe_display_move(
        desktop,
        window_ids,
        root,
        DisplayMoveProbeMode::FloatingRejection,
    )
}

fn probe_display_move(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
    mode: DisplayMoveProbeMode,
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
    let Some((window_id, sibling_window_id)) =
        window_ids.first().copied().zip(window_ids.get(1).copied())
    else {
        return Err(ProbeFailure::Failed(
            "container display move requires two helper windows in a Window Chain".into(),
        ));
    };
    let daemon = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let pre_daemon_frame = desktop
        .live_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("source tiled frame: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("source tiled frame is unreadable".into()))?;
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
        &[window_id, sibling_window_id],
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

        let focused = call_probe_rpc(
            &socket,
            "display-move-focus-first",
            "focus",
            Some(serde_json::json!({"direction": "first"})),
        )?;
        if !rpc_window_id_is(&focused["focusedWindow"], window_id) {
            return Err(ProbeFailure::Failed(format!(
                "container display move could not focus the tiled helper: {focused}"
            )));
        }
        let source_tree = call_probe_rpc(&socket, "display-move-tree-source", "tree", None)?;
        verify_tiled_window_chain(
            &source_tree,
            source_space,
            &[window_id, sibling_window_id],
            window_id,
            "initial source",
        )?;

        match mode {
            DisplayMoveProbeMode::Tiled => {
                run_tiled_display_move_cycle(
                    desktop,
                    &socket,
                    window_id,
                    sibling_window_id,
                    TiledDisplayMoveCycle {
                        label: "direction",
                        target_request_id: "display-move-direction-target",
                        restore_request_id: "display-move-direction-restore",
                        target: DisplayMoveTarget::Direction(direction),
                        restore_target: DisplayMoveTarget::Direction(restore_direction),
                        source_display: &source_display,
                        target_display: &target_display,
                        daemon_log: &probe_root.join("daemon.log"),
                        source_space,
                        target_space,
                    },
                )?;
                run_tiled_display_move_cycle(
                    desktop,
                    &socket,
                    window_id,
                    sibling_window_id,
                    TiledDisplayMoveCycle {
                        label: "exact-display",
                        target_request_id: "display-move-exact-target",
                        restore_request_id: "display-move-exact-restore",
                        target: DisplayMoveTarget::Id(&target_display.id),
                        restore_target: DisplayMoveTarget::Id(&source_display.id),
                        source_display: &source_display,
                        target_display: &target_display,
                        daemon_log: &probe_root.join("daemon.log"),
                        source_space,
                        target_space,
                    },
                )?;

                let restored_tree =
                    call_probe_rpc(&socket, "display-move-tree-restored", "tree", None)?;
                verify_tiled_window_chain(
                    &restored_tree,
                    source_space,
                    &[window_id, sibling_window_id],
                    window_id,
                    "exact-display restore",
                )?;
                require_window_absent_from_space(
                    &restored_tree,
                    target_space,
                    window_id,
                    "exact-display restore",
                )?;
            }
            DisplayMoveProbeMode::FloatingRejection => {
                let toggle =
                    call_probe_rpc(&socket, "display-move-floating", "toggleFloating", None)?;
                if toggle["layer"].as_str() != Some("floating") {
                    return Err(ProbeFailure::Failed(format!(
                        "toggleFloating did not move the helper to Floating Layer: {toggle}"
                    )));
                }
                pump_main_loop(Duration::from_millis(100));
                let rejection_baseline =
                    capture_floating_rejection_state(desktop, &socket, source_space, window_id)?;

                for (label, request_id, target) in [
                    (
                        "direction",
                        "display-move-floating-direction",
                        DisplayMoveTarget::Direction(direction),
                    ),
                    (
                        "exact-display",
                        "display-move-floating-exact",
                        DisplayMoveTarget::Id(&target_display.id),
                    ),
                ] {
                    let outcome = call_probe_rpc(
                        &socket,
                        request_id,
                        "moveContainerToDisplay",
                        Some(display_move_parameters(target, true)),
                    )?;
                    require_outcome(&outcome, "requiresTilingContainer", label)?;
                    verify_floating_rejection_unchanged(
                        desktop,
                        &socket,
                        source_space,
                        window_id,
                        label,
                        &rejection_baseline,
                    )?;
                }
            }
        }

        match mode {
            DisplayMoveProbeMode::Tiled => probe_log!(
                "container_display_move=passed window:{} sibling:{} source:{} target:{} direction:{} restore_direction:{} exact_display:{} target:follow/restore source:follow/restore",
                window_id.0,
                sibling_window_id.0,
                source_space.0,
                target_space.0,
                direction.as_str(),
                restore_direction.as_str(),
                target_display.id.0,
            ),
            DisplayMoveProbeMode::FloatingRejection => probe_log!(
                "floating_display_move_rejection=passed window:{} source:{} direction:{} exact_display:{} result:requiresTilingContainer zero_side_effects",
                window_id.0,
                source_space.0,
                direction.as_str(),
                target_display.id.0,
            ),
        }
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
    let cleanup = restore_probe_window(
        desktop,
        window_id,
        source_space,
        &source_display,
        pre_daemon_frame,
    );
    let _ = fs::remove_file(&socket);
    match (result, cleanup) {
        (Ok(()), Ok(())) => Ok(ProbeOutcome::Passed),
        (Err(error), Ok(())) => Err(error),
        (Ok(()), Err(error)) => Err(error),
        (Err(primary), Err(cleanup)) => Err(ProbeFailure::Failed(format!(
            "{primary:?}; cleanup also failed: {cleanup:?}"
        ))),
    }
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

fn call_probe_rpc(
    socket: &Path,
    id: &str,
    method: &str,
    params: Option<serde_json::Value>,
) -> Result<serde_json::Value, ProbeFailure> {
    let mut request = serde_json::json!({"id": id, "method": method});
    if let Some(params) = params {
        request["params"] = params;
    }
    let payload = serde_json::to_string(&request)
        .map_err(|error| ProbeFailure::Failed(format!("encode {method} RPC: {error}")))?;
    let response = send_probe_rpc(socket, &payload, Duration::from_secs(12))?;
    let value: serde_json::Value = serde_json::from_str(&response).map_err(|error| {
        ProbeFailure::Failed(format!(
            "{method} returned malformed RPC JSON: {error}: {response}"
        ))
    })?;
    if value["success"].as_bool() != Some(true) {
        return Err(ProbeFailure::Failed(format!(
            "{method} RPC failed: {} ({response})",
            value["error"].as_str().unwrap_or("unknown error")
        )));
    }
    Ok(value["data"].clone())
}

fn require_outcome(
    data: &serde_json::Value,
    expected: &str,
    operation: &str,
) -> Result<(), ProbeFailure> {
    if data["outcome"].as_str() == Some(expected) {
        return Ok(());
    }
    Err(ProbeFailure::Failed(format!(
        "{operation} returned {} instead of {expected}: {data}",
        data["outcome"]
    )))
}

fn run_tiled_display_move_cycle(
    desktop: &SystemDesktop,
    socket: &Path,
    window_id: WindowId,
    sibling_window_id: WindowId,
    cycle: TiledDisplayMoveCycle<'_>,
) -> Result<(), ProbeFailure> {
    let target_label = format!("{} target", cycle.label);
    let moved = call_probe_rpc(
        socket,
        cycle.target_request_id,
        "moveContainerToDisplay",
        Some(display_move_parameters(cycle.target, true)),
    )
    .map_err(|error| with_daemon_log(error, cycle.daemon_log))?;
    require_outcome(&moved, "moved", &target_label)?;
    wait_for_follow_agreement(
        desktop,
        socket,
        window_id,
        cycle.target_space,
        &target_label,
    )?;
    let target_tree = call_probe_rpc(
        socket,
        &format!("{}-tree", cycle.target_request_id),
        "tree",
        None,
    )?;
    verify_tiled_window_chain(
        &target_tree,
        cycle.target_space,
        &[window_id],
        window_id,
        &target_label,
    )?;
    require_window_absent_from_space(&target_tree, cycle.source_space, window_id, &target_label)?;
    require_window_in_tiled_space(
        &target_tree,
        cycle.source_space,
        sibling_window_id,
        &target_label,
    )?;

    let restore_label = format!("{} restore", cycle.label);
    let restored = call_probe_rpc(
        socket,
        cycle.restore_request_id,
        "moveContainerToDisplay",
        Some(display_move_parameters(cycle.restore_target, true)),
    )
    .map_err(|error| with_daemon_log(error, cycle.daemon_log))?;
    require_outcome(&restored, "moved", &restore_label)?;
    wait_for_follow_agreement(
        desktop,
        socket,
        window_id,
        cycle.source_space,
        &restore_label,
    )?;
    let restore_tree = call_probe_rpc(
        socket,
        &format!("{}-tree", cycle.restore_request_id),
        "tree",
        None,
    )?;
    verify_tiled_window_chain(
        &restore_tree,
        cycle.source_space,
        &[window_id, sibling_window_id],
        window_id,
        &restore_label,
    )?;
    require_window_absent_from_space(&restore_tree, cycle.target_space, window_id, &restore_label)?;

    let active = desktop
        .active_space()
        .map_err(|error| ProbeFailure::Failed(format!("{restore_label} active Space: {error}")))?;
    if active != Some(cycle.source_space) {
        return Err(ProbeFailure::Failed(format!(
            "{restore_label} left active Space {:?} instead of #{}",
            active, cycle.source_space.0
        )));
    }
    let source_display_id = &cycle.source_display.id;
    let target_display_id = &cycle.target_display.id;
    probe_log!(
        "container_display_move_cycle=passed label:{} window:{} source:{} target:{} reverse:{} source_display:{} target_display:{}",
        cycle.label,
        window_id.0,
        cycle.source_space.0,
        cycle.target_space.0,
        matches!(cycle.restore_target, DisplayMoveTarget::Direction(_)),
        source_display_id.0,
        target_display_id.0
    );
    Ok(())
}

fn with_daemon_log(error: ProbeFailure, daemon_log: &Path) -> ProbeFailure {
    let log = fs::read_to_string(daemon_log).unwrap_or_default();
    ProbeFailure::Failed(format!("{error:?}; daemon log: {log}"))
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
        let membership = desktop
            .spaces_of_window(window_id)
            .map_err(|error| ProbeFailure::Failed(format!("window Space readback: {error}")))?;
        let status = call_probe_rpc(socket, "display-move-status", "status", None)?;
        let daemon_focus = status["focusedWindowID"].as_str();
        let in_expected_space = membership
            .as_ref()
            .is_some_and(|spaces| spaces.as_slice() == [expected_space]);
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
                "{label} did not agree on focus: expected window #{} exclusively in Space #{}, actual AX focus={actual_focus:?}, membership={membership:?}, daemon status={status}",
                window_id.0, expected_space.0
            )));
        }
        pump_main_loop(Duration::from_millis(50));
    }
}

fn verify_tiled_window_chain(
    tree: &serde_json::Value,
    expected_space: spool_domain::SpaceId,
    window_ids: &[WindowId],
    focused_window_id: WindowId,
    label: &str,
) -> Result<(), ProbeFailure> {
    let target = space_entry(tree, expected_space, label)?;
    let focused = focused_window_id.0.to_string();
    let current = target["current"].as_bool() == Some(true);
    if !current || !tree_contains_focused_window(&target["tree"], &focused) {
        return Err(ProbeFailure::Failed(format!(
            "{label} must leave window #{} focused in Space #{}'s current Window Chain: {tree}",
            focused_window_id.0, expected_space.0
        )));
    }
    for window_id in window_ids {
        let window = window_id.0.to_string();
        if !json_contains_window_id(&target["tree"], &window)
            || floating_contains_window(&target["floating"], &window)
        {
            return Err(ProbeFailure::Failed(format!(
                "{label} must keep window #{} in Space #{}'s tiled Window Chain: {tree}",
                window_id.0, expected_space.0
            )));
        }
    }
    let actual_order = tree_window_ids(&target["tree"]);
    if actual_order != window_ids {
        return Err(ProbeFailure::Failed(format!(
            "{label} restored the wrong Window Chain order: expected {window_ids:?}, got {actual_order:?}: {tree}"
        )));
    }
    Ok(())
}

fn require_window_in_tiled_space(
    tree: &serde_json::Value,
    expected_space: spool_domain::SpaceId,
    window_id: WindowId,
    label: &str,
) -> Result<(), ProbeFailure> {
    let entry = space_entry(tree, expected_space, label)?;
    let window = window_id.0.to_string();
    if !json_contains_window_id(&entry["tree"], &window)
        || floating_contains_window(&entry["floating"], &window)
    {
        return Err(ProbeFailure::Failed(format!(
            "{label} did not leave window #{} in Space #{}'s tiled Window Chain: {tree}",
            window_id.0, expected_space.0
        )));
    }
    Ok(())
}

fn capture_floating_rejection_state(
    desktop: &SystemDesktop,
    socket: &Path,
    source_space: spool_domain::SpaceId,
    window_id: WindowId,
) -> Result<FloatingRejectionState, ProbeFailure> {
    let tree = call_probe_rpc(socket, "display-move-floating-baseline-tree", "tree", None)?;
    verify_floating_container(
        &tree,
        source_space,
        window_id,
        "floating rejection baseline",
    )?;
    let status = call_probe_rpc(
        socket,
        "display-move-floating-baseline-status",
        "status",
        None,
    )?;
    let frame = read_window_frame(desktop, window_id, "floating rejection baseline")?;
    let membership = desktop
        .spaces_of_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("floating membership: {error}")))?
        .ok_or_else(|| ProbeFailure::Failed("floating membership is unreadable".into()))?;
    if membership.as_slice() != [source_space] {
        return Err(ProbeFailure::Failed(format!(
            "floating rejection baseline membership must be exactly Space #{}: {membership:?}",
            source_space.0
        )));
    }
    let ax_focus = desktop
        .focused_window()
        .map_err(|error| ProbeFailure::Failed(format!("floating AX focus: {error}")))?
        .map(|window| window.id())
        .ok_or_else(|| {
            ProbeFailure::Failed("floating rejection baseline has no AX focus".into())
        })?;
    if ax_focus != window_id {
        return Err(ProbeFailure::Failed(format!(
            "floating rejection baseline AX focus is {ax_focus:?}, expected #{}",
            window_id.0
        )));
    }
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("floating displays: {error}")))?;
    let display_spaces = displays
        .into_iter()
        .map(|display| (display.id, display.current_space))
        .collect::<Vec<_>>();
    if !display_spaces
        .iter()
        .any(|(_, current)| *current == Some(source_space))
    {
        return Err(ProbeFailure::Failed(format!(
            "floating rejection baseline has no display on source Space #{}: {display_spaces:?}",
            source_space.0
        )));
    }
    let daemon_windows = daemon_window_snapshot(&status)?;
    if daemon_windows.focused_window_id != window_id.0.to_string() {
        return Err(ProbeFailure::Failed(format!(
            "floating rejection baseline daemon focus is {:?}, expected #{}",
            daemon_windows.focused_window_id, window_id.0
        )));
    }
    Ok(FloatingRejectionState {
        frame,
        membership,
        ax_focus,
        daemon_windows,
        tree,
        display_spaces,
    })
}

fn daemon_window_snapshot(
    status: &serde_json::Value,
) -> Result<DaemonWindowSnapshot, ProbeFailure> {
    let focused_window_id = status["focusedWindowID"]
        .as_str()
        .ok_or_else(|| ProbeFailure::Failed("status has no focusedWindowID".into()))?
        .to_owned();
    let tiled_window_count = status["tiledWindows"]
        .as_str()
        .and_then(|count| count.parse().ok())
        .ok_or_else(|| ProbeFailure::Failed("status has invalid tiledWindows".into()))?;
    let floating_window_count = status["floatingWindows"]
        .as_str()
        .and_then(|count| count.parse().ok())
        .ok_or_else(|| ProbeFailure::Failed("status has invalid floatingWindows".into()))?;
    if tiled_window_count == 0 || floating_window_count == 0 {
        return Err(ProbeFailure::Failed(format!(
            "floating rejection baseline needs tiled and floating windows: tiled={tiled_window_count}, floating={floating_window_count}"
        )));
    }
    Ok(DaemonWindowSnapshot {
        focused_window_id,
        tiled_window_count,
        floating_window_count,
    })
}

fn verify_floating_rejection_unchanged(
    desktop: &SystemDesktop,
    socket: &Path,
    source_space: spool_domain::SpaceId,
    window_id: WindowId,
    label: &str,
    baseline: &FloatingRejectionState,
) -> Result<(), ProbeFailure> {
    let frame = read_window_frame(desktop, window_id, label)?;
    if !FloatingGeometry::rects_identical(frame, baseline.frame) {
        return Err(ProbeFailure::Failed(format!(
            "{label} changed the floating frame: before={:?} after={:?}",
            baseline.frame, frame
        )));
    }
    let membership = desktop
        .spaces_of_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("{label} membership: {error}")))?
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} membership is unreadable")))?;
    if membership != baseline.membership {
        return Err(ProbeFailure::Failed(format!(
            "{label} changed Space membership: before={:?} after={:?}",
            baseline.membership, membership
        )));
    }
    let ax_focus = desktop
        .focused_window()
        .map_err(|error| ProbeFailure::Failed(format!("{label} AX focus: {error}")))?
        .map(|window| window.id())
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} has no AX focus")))?;
    if ax_focus != baseline.ax_focus {
        return Err(ProbeFailure::Failed(format!(
            "{label} changed AX focus: before={:?} after={ax_focus:?}",
            baseline.ax_focus
        )));
    }
    let status = call_probe_rpc(socket, "display-move-floating-status", "status", None)?;
    let daemon_windows = daemon_window_snapshot(&status)?;
    if daemon_windows != baseline.daemon_windows {
        return Err(ProbeFailure::Failed(format!(
            "{label} changed daemon window/focus facts: before={:?} after={daemon_windows:?}",
            baseline.daemon_windows
        )));
    }
    let tree = call_probe_rpc(socket, "display-move-floating-tree", "tree", None)?;
    verify_floating_container(&tree, source_space, window_id, label)?;
    if tree != baseline.tree {
        return Err(ProbeFailure::Failed(format!(
            "{label} changed tree or focus ownership: before={} after={tree}",
            baseline.tree
        )));
    }
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("{label} displays: {error}")))?;
    let display_spaces = displays
        .into_iter()
        .map(|display| (display.id, display.current_space))
        .collect::<Vec<_>>();
    if display_spaces != baseline.display_spaces {
        return Err(ProbeFailure::Failed(format!(
            "{label} changed a display's current Space (follow state): before={:?} after={:?}",
            baseline.display_spaces, display_spaces
        )));
    }
    Ok(())
}

fn verify_floating_container(
    tree: &serde_json::Value,
    expected_space: spool_domain::SpaceId,
    window_id: WindowId,
    label: &str,
) -> Result<(), ProbeFailure> {
    let target = space_entry(tree, expected_space, label)?;
    let window = window_id.0.to_string();
    let floating = target["floating"].as_array().is_some_and(|containers| {
        containers.iter().any(|container| {
            container["windowId"].as_str() == Some(window.as_str())
                && container["focused"].as_bool() == Some(true)
        })
    });
    if !floating
        || json_contains_window_id(&target["tree"], &window)
        || target["current"].as_bool() != Some(true)
    {
        return Err(ProbeFailure::Failed(format!(
            "{label} did not leave the focused Floating Container current in Space #{}: {tree}",
            expected_space.0
        )));
    }
    Ok(())
}

fn require_window_absent_from_space(
    tree: &serde_json::Value,
    space: spool_domain::SpaceId,
    window_id: WindowId,
    label: &str,
) -> Result<(), ProbeFailure> {
    let window = window_id.0.to_string();
    let entry = space_entry(tree, space, label)?;
    if json_contains_window_id(&entry["tree"], &window)
        || floating_contains_window(&entry["floating"], &window)
    {
        return Err(ProbeFailure::Failed(format!(
            "{label} left window #{} in Space #{}: {tree}",
            window_id.0, space.0
        )));
    }
    Ok(())
}

fn space_entry<'a>(
    tree: &'a serde_json::Value,
    expected_space: spool_domain::SpaceId,
    label: &str,
) -> Result<&'a serde_json::Value, ProbeFailure> {
    let space_id = expected_space.0.to_string();
    tree["spaces"]
        .as_array()
        .and_then(|spaces| {
            spaces
                .iter()
                .find(|space| space["spaceId"].as_str() == Some(space_id.as_str()))
        })
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "{label} tree does not contain Space #{}: {tree}",
                expected_space.0
            ))
        })
}

fn tree_contains_focused_window(value: &serde_json::Value, window_id: &str) -> bool {
    json_contains_window(value, window_id, true)
}

fn floating_contains_window(value: &serde_json::Value, window_id: &str) -> bool {
    value.as_array().is_some_and(|containers| {
        containers
            .iter()
            .any(|container| container["windowId"].as_str() == Some(window_id))
    })
}

fn json_contains_window_id(value: &serde_json::Value, window_id: &str) -> bool {
    json_contains_window(value, window_id, false)
}

fn tree_window_ids(value: &serde_json::Value) -> Vec<WindowId> {
    let mut window_ids = Vec::new();
    fn visit(value: &serde_json::Value, output: &mut Vec<WindowId>) {
        if let Some(window_id) = value["windowId"]
            .as_str()
            .and_then(|window| window.parse::<u32>().ok())
        {
            output.push(WindowId(window_id));
            return;
        }
        for child in value["children"].as_array().into_iter().flatten() {
            visit(child, output);
        }
    }
    visit(value, &mut window_ids);
    window_ids
}

fn json_contains_window(value: &serde_json::Value, window_id: &str, require_focused: bool) -> bool {
    match value {
        serde_json::Value::Object(object) => {
            let matches_window =
                object.get("windowId").and_then(|value| value.as_str()) == Some(window_id);
            let matches_focus = !require_focused
                || object.get("focused").and_then(|value| value.as_bool()) == Some(true);
            (matches_window && matches_focus)
                || object
                    .values()
                    .any(|value| json_contains_window(value, window_id, require_focused))
        }
        serde_json::Value::Array(values) => values
            .iter()
            .any(|value| json_contains_window(value, window_id, require_focused)),
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::String(_) => false,
    }
}

fn read_window_frame(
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

fn restore_probe_window(
    desktop: &SystemDesktop,
    window_id: WindowId,
    source_space: spool_domain::SpaceId,
    source_display: &spool_domain::DisplayInfo,
    source_frame: Rect,
) -> Result<(), ProbeFailure> {
    let mut failures = Vec::new();
    let membership_restored = match desktop.spaces_of_window(window_id) {
        Ok(Some(spaces)) if spaces.as_slice() == [source_space] => true,
        Ok(Some(_)) | Ok(None) => false,
        Err(error) => {
            failures.push(format!("read membership before cleanup: {error}"));
            false
        }
    };
    if !membership_restored {
        match desktop.move_windows_to_space(&[window_id], source_space) {
            spool_domain::WindowSpaceMoveOutcome::Dispatched
            | spool_domain::WindowSpaceMoveOutcome::Indeterminate => {
                if let Err(error) =
                    wait_for_exact_window_space(desktop, window_id, source_space, "cleanup")
                {
                    failures.push(error);
                }
            }
            spool_domain::WindowSpaceMoveOutcome::Unsupported
            | spool_domain::WindowSpaceMoveOutcome::Failed => {
                failures.push("move window back to source Space failed".into());
            }
        }
    }
    match desktop.switch_space(
        source_space,
        &source_display.id,
        spool_domain::SpaceSwitchAnimation::System,
        spool_domain::SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
        None,
    ) {
        // The probe never arms the override slot, so a readback cannot be
        // interrupted; the arm exists for exhaustiveness only.
        spool_domain::SpaceSwitchOutcome::Switched
        | spool_domain::SpaceSwitchOutcome::Noop
        | spool_domain::SpaceSwitchOutcome::Superseded => {}
        spool_domain::SpaceSwitchOutcome::Unsupported
        | spool_domain::SpaceSwitchOutcome::Failed => {
            failures.push("switch to source Space failed".into());
        }
    }
    if let Err(error) = SystemWindowWriter::new().place(window_id, source_frame, false) {
        failures.push(format!("restore source frame failed: {error}"));
    } else if let Err(error) = wait_for_window_frame(desktop, window_id, source_frame, "cleanup") {
        failures.push(error);
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(ProbeFailure::Failed(format!(
            "container display move cleanup failed: {}",
            failures.join("; ")
        )))
    }
}

fn wait_for_window_frame(
    desktop: &SystemDesktop,
    window_id: WindowId,
    expected: Rect,
    label: &str,
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match read_window_frame(desktop, window_id, label) {
            Ok(observed) if frames_match_with_accessibility_rounding(observed, expected) => {
                return Ok(());
            }
            Ok(observed) if Instant::now() >= deadline => {
                return Err(format!(
                    "{label} left window #{} at {observed:?}, expected {expected:?}",
                    window_id.0
                ));
            }
            Err(error) if Instant::now() >= deadline => return Err(format!("{error:?}")),
            Ok(_) | Err(_) => pump_main_loop(Duration::from_millis(50)),
        }
    }
}

fn wait_for_exact_window_space(
    desktop: &SystemDesktop,
    window_id: WindowId,
    expected_space: spool_domain::SpaceId,
    label: &str,
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) if spaces.as_slice() == [expected_space] => return Ok(()),
            Ok(other) if Instant::now() >= deadline => {
                return Err(format!(
                    "{label} left window #{} in {other:?}, expected only Space #{}",
                    window_id.0, expected_space.0
                ));
            }
            Err(error) if Instant::now() >= deadline => {
                return Err(format!(
                    "{label} could not read window #{} membership: {error}",
                    window_id.0
                ));
            }
            Ok(_) | Err(_) => pump_main_loop(Duration::from_millis(50)),
        }
    }
}

fn rpc_window_id_is(value: &serde_json::Value, expected: WindowId) -> bool {
    value
        .as_str()
        .and_then(|value| value.parse::<u32>().ok())
        .map(WindowId)
        == Some(expected)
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

fn frames_match_with_accessibility_rounding(observed: Rect, expected: Rect) -> bool {
    const ACCESSIBILITY_ROUNDING_TOLERANCE: f64 = 1.0;
    (observed.origin.x - expected.origin.x).abs() <= ACCESSIBILITY_ROUNDING_TOLERANCE
        && (observed.origin.y - expected.origin.y).abs() <= ACCESSIBILITY_ROUNDING_TOLERANCE
        && (observed.size.width - expected.size.width).abs() <= ACCESSIBILITY_ROUNDING_TOLERANCE
        && (observed.size.height - expected.size.height).abs() <= ACCESSIBILITY_ROUNDING_TOLERANCE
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
    fn cleanup_and_rejection_use_distinct_frame_tolerances() {
        let expected = Rect::new(10.0, 20.0, 100.0, 200.0);
        let one_point = Rect::new(11.0, 20.0, 100.0, 200.0);
        let beyond_rounding = Rect::new(11.01, 20.0, 100.0, 200.0);

        assert!(!FloatingGeometry::rects_equal(expected, one_point));
        assert!(!FloatingGeometry::rects_identical(expected, one_point));
        assert!(FloatingGeometry::rects_identical(expected, expected));
        assert!(frames_match_with_accessibility_rounding(
            expected, one_point
        ));
        assert!(!frames_match_with_accessibility_rounding(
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

    #[test]
    fn tiled_chain_assertions_require_both_helpers_and_a_focused_leaf() {
        let tree = serde_json::json!({
            "spaces": [{
                "spaceId": "7",
                "current": true,
                "tree": {
                    "kind": "split",
                    "focused": false,
                    "children": [
                        { "kind": "leaf", "windowId": "42", "focused": true },
                        { "kind": "leaf", "windowId": "43", "focused": false }
                    ]
                },
                "floating": []
            }]
        });

        assert!(
            verify_tiled_window_chain(
                &tree,
                spool_domain::SpaceId(7),
                &[WindowId(42), WindowId(43)],
                WindowId(42),
                "test chain",
            )
            .is_ok()
        );
        assert!(
            verify_tiled_window_chain(
                &tree,
                spool_domain::SpaceId(7),
                &[WindowId(42), WindowId(44)],
                WindowId(42),
                "test chain",
            )
            .is_err()
        );
        assert!(
            verify_tiled_window_chain(
                &tree,
                spool_domain::SpaceId(7),
                &[WindowId(42), WindowId(43)],
                WindowId(43),
                "test chain",
            )
            .is_err()
        );
    }

    #[test]
    fn tree_assertions_distinguish_tiling_focus_from_floating_ownership() {
        let tree = serde_json::json!({
            "spaces": [{
                "spaceId": "7",
                "current": true,
                "tree": {
                    "kind": "split",
                    "focused": false,
                    "children": [{
                        "kind": "leaf",
                        "windowId": "42",
                        "focused": true
                    }]
                },
                "floating": [{
                    "windowId": "43",
                    "focused": false
                }]
            }]
        });

        assert!(tree_contains_focused_window(
            &tree["spaces"][0]["tree"],
            "42"
        ));
        assert!(!tree_contains_focused_window(
            &tree["spaces"][0]["tree"],
            "43"
        ));
        assert!(floating_contains_window(
            &tree["spaces"][0]["floating"],
            "43"
        ));
        assert!(json_contains_window_id(&tree["spaces"][0]["tree"], "42"));
        assert!(!json_contains_window_id(&tree["spaces"][0]["tree"], "43"));
    }
}
