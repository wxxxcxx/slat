use super::assertions::{
    require_space, require_tree_windows, require_window_set, restore_window_membership_if_needed,
    tree_window_ids, wait_for_active_space, wait_for_moved_membership, wait_for_rpc_count,
};
use crate::restore_probes::{
    probe_socket_path, send_probe_rpc, wait_for_child_exit, wait_for_live_socket,
    wait_for_log_stage,
};
use crate::*;

pub(crate) fn probe_window_chain_space_move(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
) -> Result<ProbeOutcome, ProbeFailure> {
    let Some((first, second)) = window_ids.first().copied().zip(window_ids.get(1).copied()) else {
        return Err(ProbeFailure::Failed(
            "split Container Space move requires two helper windows".into(),
        ));
    };
    let Some(anchor) = window_ids.get(2).copied() else {
        return Err(ProbeFailure::Failed(
            "split Container Space move requires a target-tree anchor window".into(),
        ));
    };
    let windows = [first, second];
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    let Some(display) = displays.iter().find(|display| display.is_active) else {
        return Ok(ProbeOutcome::Skipped(
            "split Container Space move requires an active display".into(),
        ));
    };
    let Some(source_space) = display.current_space else {
        return Ok(ProbeOutcome::Skipped(
            "split Container Space move requires an active Space".into(),
        ));
    };
    let Some(target_space) = display.spaces.as_ref().and_then(|spaces| {
        spaces
            .iter()
            .find(|space| {
                space.id != source_space
                    && space.kind == slat_platform_api::legacy::SpaceType::UserDesktop
            })
            .map(|space| space.id)
    }) else {
        return Ok(ProbeOutcome::Skipped(
            "split Container Space move requires a second ordinary Space".into(),
        ));
    };
    match desktop.move_windows_to_space(&[anchor], target_space) {
        slat_platform_api::legacy::WindowSpaceMoveOutcome::Unsupported => {
            return Ok(ProbeOutcome::Skipped(
                "split Container Space move bridge is unavailable during anchor setup".into(),
            ));
        }
        slat_platform_api::legacy::WindowSpaceMoveOutcome::Failed => {
            return Err(ProbeFailure::Failed(
                "split Container Space move could not place the target anchor".into(),
            ));
        }
        slat_platform_api::legacy::WindowSpaceMoveOutcome::Dispatched
        | slat_platform_api::legacy::WindowSpaceMoveOutcome::Indeterminate => {}
    }
    wait_for_moved_membership(desktop, &[anchor], source_space, target_space)?;
    let daemon = std::env::var_os("SLAT_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SLAT_RUST_DAEMON_PATH is not set".into()))?;
    let probe_root = root.join("split-container-space-move");
    fs::create_dir_all(&probe_root)
        .map_err(|error| format!("create split Container Space move dir: {error}"))?;
    fs::write(probe_root.join("config.toml"), "keys = []\n")
        .map_err(|error| format!("write split move probe config: {error}"))?;
    let socket = probe_socket_path("split-space-move");
    let mut child = spawn_split_space_daemon(
        &daemon,
        &windows,
        anchor,
        target_space,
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

        let before = rpc_data(&socket, "split-space-tree-before", "tree", None)?;
        require_space(&before, source_space, true, "source before move")?;
        require_space(&before, target_space, false, "target before move")?;
        let initial_ids = tree_window_ids(&before, source_space)?;
        require_window_set(&initial_ids, &windows, "seeded chain")?;
        require_tree_windows(&before, target_space, &[anchor], "target before move")?;

        let focused = rpc_data(
            &socket,
            "split-space-focus-first",
            "focus",
            Some(serde_json::json!({"direction": "first"})),
        )?;
        if !rpc_window_id_is(&focused["focusedWindow"], first) {
            return Err(ProbeFailure::Failed(format!(
                "focus first did not select the first Window Chain entry: {focused}"
            )));
        }

        let forward = rpc_data(
            &socket,
            "split-space-move-forward",
            "moveContainerToSpace",
            Some(serde_json::json!({
                "spaceId": target_space.0.to_string(),
                "follow": "false",
            })),
        )?;
        require_outcome(&forward, "moved", "moveContainerToSpace forward")?;
        wait_for_moved_membership(desktop, &[first], source_space, target_space)?;
        wait_for_rpc_count(
            &probe_root.join("daemon.log"),
            "moveContainerToSpace",
            1,
            Duration::from_secs(2),
        )?;

        let moved = rpc_data(&socket, "split-space-tree-moved", "tree", None)?;
        require_tree_windows(&moved, source_space, &[second], "source after move")?;
        require_tree_windows(&moved, target_space, &[anchor, first], "target after move")?;
        let status = rpc_data(&socket, "split-space-status-moved", "status", None)?;
        if !rpc_window_id_is(&status["focusedWindowID"], second) {
            return Err(ProbeFailure::Failed(format!(
                "moving the focused chain entry must select its successor: {status}"
            )));
        }
        let active = desktop
            .active_space()
            .map_err(|error| ProbeFailure::Failed(format!("active Space after move: {error}")))?;
        if active != Some(source_space) {
            return Err(ProbeFailure::Failed(format!(
                "default follow=false changed the active Space from #{} to {active:?}",
                source_space.0
            )));
        }

        let switched = rpc_data(
            &socket,
            "split-space-switch-target",
            "switchSpace",
            Some(serde_json::json!({"spaceId": target_space.0.to_string()})),
        )?;
        require_outcome(&switched, "switched", "switchSpace to target")?;
        wait_for_active_space(desktop, target_space)?;

        let restore = rpc_data(
            &socket,
            "split-space-move-restore",
            "moveContainerToSpace",
            Some(serde_json::json!({
                "spaceId": source_space.0.to_string(),
                "follow": "false",
            })),
        )?;
        require_outcome(&restore, "moved", "moveContainerToSpace restore")?;
        wait_for_moved_membership(desktop, &[first], target_space, source_space)?;

        let restored = rpc_data(&socket, "split-space-tree-restored", "tree", None)?;
        require_tree_windows(&restored, target_space, &[anchor], "target after restore")?;
        require_tree_windows(
            &restored,
            source_space,
            &[first, second],
            "source after restore",
        )?;

        let switched_back = rpc_data(
            &socket,
            "split-space-switch-source",
            "switchSpace",
            Some(serde_json::json!({"spaceId": source_space.0.to_string()})),
        )?;
        require_outcome(&switched_back, "switched", "switchSpace to source")?;
        wait_for_active_space(desktop, source_space)?;
        wait_for_rpc_count(
            &probe_root.join("daemon.log"),
            "moveContainerToSpace",
            2,
            Duration::from_secs(2),
        )?;

        let final_tree = rpc_data(&socket, "split-space-tree-final", "tree", None)?;
        require_tree_windows(
            &final_tree,
            source_space,
            &[first, second],
            "final source chain",
        )?;
        require_tree_windows(&final_tree, target_space, &[anchor], "final target tree")?;
        require_space(&final_tree, source_space, true, "final source Space")?;
        require_space(&final_tree, target_space, false, "final target Space")?;

        probe_log!(
            "window_chain_space_move=passed moved:{} successor:{} anchor:{} source:{} target:{} \
             follow:false requests:forward=1,total=2",
            first.0,
            second.0,
            anchor.0,
            source_space.0,
            target_space.0
        );
        Ok(())
    })();

    let _ = send_probe_rpc(
        &socket,
        r#"{"id":"split-space-quit","method":"quit"}"#,
        Duration::from_secs(12),
    );
    let _ = wait_for_child_exit(&mut child, Duration::from_secs(8));
    if child.try_wait().ok().flatten().is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    restore_window_membership_if_needed(desktop, &[first, second, anchor], source_space);
    let _ = desktop.switch_space(
        source_space,
        &display.id,
        slat_platform_api::legacy::SpaceSwitchAnimation::System,
        slat_platform_api::legacy::SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
        None,
    );
    let _ = fs::remove_file(&socket);
    result.map(|_| ProbeOutcome::Passed)
}

fn spawn_split_space_daemon(
    daemon: &Path,
    window_ids: &[WindowId; 2],
    anchor: WindowId,
    target_space: slat_platform_api::legacy::SpaceId,
    root: &Path,
    socket: &Path,
) -> Result<Child, ProbeFailure> {
    let output = fs::File::create(root.join("daemon.out"))
        .map_err(|error| format!("create split move daemon output: {error}"))?;
    let error_output = output
        .try_clone()
        .map_err(|error| format!("clone split move daemon output: {error}"))?;
    Command::new(daemon)
        .arg("run")
        .env("SLAT_SOCKET_PATH", socket)
        .env("SLAT_DAEMON_LOG", root.join("daemon.log"))
        .env("SLAT_CONFIG_PATH", root.join("config.toml"))
        .env(
            "SLAT_SYSTEM_PROBE_WINDOW_IDS",
            window_ids
                .iter()
                .map(|window_id| window_id.0.to_string())
                .collect::<Vec<_>>()
                .join(","),
        )
        .env(
            "SLAT_SYSTEM_PROBE_TARGET_SPACE_ID",
            target_space.0.to_string(),
        )
        .env("SLAT_SYSTEM_PROBE_TARGET_WINDOW_ID", anchor.0.to_string())
        .env("SLAT_E2E_EMPTY_DESKTOP", "1")
        .stdin(std::process::Stdio::null())
        .stdout(output)
        .stderr(error_output)
        .spawn()
        .map_err(|error| ProbeFailure::Failed(format!("spawn split move daemon: {error}")))
}

pub(super) fn rpc_data(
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
    let response = send_probe_rpc(socket, &payload, Duration::from_secs(10))?;
    let response: serde_json::Value = serde_json::from_str(&response).map_err(|error| {
        ProbeFailure::Failed(format!("decode {method} RPC: {error}; {response}"))
    })?;
    if response["success"] != true {
        return Err(ProbeFailure::Failed(format!(
            "{method} RPC failed: {}",
            response["error"].as_str().unwrap_or("unknown error")
        )));
    }
    Ok(response["data"].clone())
}

fn require_outcome(
    data: &serde_json::Value,
    expected: &str,
    operation: &str,
) -> Result<(), ProbeFailure> {
    if data["outcome"] == expected {
        return Ok(());
    }
    Err(ProbeFailure::Failed(format!(
        "{operation} returned {} instead of {expected}: {data}",
        data["outcome"]
    )))
}

pub(super) fn rpc_window_id_is(value: &serde_json::Value, expected: WindowId) -> bool {
    value
        .as_str()
        .and_then(|value| value.parse::<u32>().ok())
        .map(WindowId)
        == Some(expected)
}
