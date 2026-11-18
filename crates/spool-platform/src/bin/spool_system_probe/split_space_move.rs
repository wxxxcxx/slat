use super::*;
use crate::restore_probes::{
    probe_socket_path, send_probe_rpc, wait_for_child_exit, wait_for_live_socket,
    wait_for_log_stage,
};

pub(super) fn probe_split_container_space_move(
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
                space.id != source_space && space.kind == spool_domain::SpaceType::UserDesktop
            })
            .map(|space| space.id)
    }) else {
        return Ok(ProbeOutcome::Skipped(
            "split Container Space move requires a second ordinary Space".into(),
        ));
    };
    match desktop.move_windows_to_space(&[anchor], target_space) {
        spool_domain::WindowSpaceMoveOutcome::Unsupported => {
            return Ok(ProbeOutcome::Skipped(
                "split Container Space move bridge is unavailable during anchor setup".into(),
            ));
        }
        spool_domain::WindowSpaceMoveOutcome::Failed => {
            return Err(ProbeFailure::Failed(
                "split Container Space move could not place the target anchor".into(),
            ));
        }
        spool_domain::WindowSpaceMoveOutcome::Dispatched
        | spool_domain::WindowSpaceMoveOutcome::Indeterminate => {}
    }
    wait_for_moved_membership(desktop, &[anchor], source_space, target_space)?;
    let daemon = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let probe_root = root.join("split-container-space-move");
    fs::create_dir_all(&probe_root)
        .map_err(|error| format!("create split Container Space move dir: {error}"))?;
    fs::write(probe_root.join("init.lua"), "keys = {}\n")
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
        let initial = split_snapshot(&before, source_space)?;
        require_window_set(&initial.window_ids, &windows, "seeded split")?;
        let target_before = leaf_snapshot(&before, target_space, anchor)?;

        rpc_data(
            &socket,
            "split-space-focus-parent",
            "focus",
            Some(serde_json::json!({"direction": "parent"})),
        )?;
        let focused = rpc_data(&socket, "split-space-tree-focused", "tree", None)?;
        let focused_split = split_snapshot(&focused, source_space)?;
        if focused_split.root["focused"] != true {
            return Err(ProbeFailure::Failed(format!(
                "focus parent did not focus the split root: {}",
                focused_split.root
            )));
        }

        let forward = rpc_data(
            &socket,
            "split-space-move-forward",
            "moveContainerToSpace",
            Some(serde_json::json!({"spaceId": target_space.0.to_string()})),
        )?;
        require_outcome(&forward, "moved", "moveContainerToSpace forward")?;
        wait_for_moved_membership(desktop, &windows, source_space, target_space)?;
        wait_for_rpc_count(
            &probe_root.join("daemon.log"),
            "moveContainerToSpace",
            1,
            Duration::from_secs(2),
        )?;

        let moved = rpc_data(&socket, "split-space-tree-moved", "tree", None)?;
        require_empty_space(&moved, source_space, "source after move")?;
        require_space(&moved, source_space, true, "source after move")?;
        require_space(&moved, target_space, false, "target after move")?;
        require_split_inserted_without_retile(
            &moved,
            target_space,
            &target_before.root,
            &focused_split.root,
        )?;

        let status = rpc_data(&socket, "split-space-status-moved", "status", None)?;
        if status["focusedWindowID"] != "none" {
            return Err(ProbeFailure::Failed(format!(
                "moving the only source split must leave source focus at none: {status}"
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
            Some(serde_json::json!({"spaceId": source_space.0.to_string()})),
        )?;
        require_outcome(&restore, "moved", "moveContainerToSpace restore")?;
        wait_for_moved_membership(desktop, &windows, target_space, source_space)?;

        let restored = rpc_data(&socket, "split-space-tree-restored", "tree", None)?;
        require_leaf_root(
            &restored,
            target_space,
            &target_before.root,
            "target after restore",
        )?;
        let restored_split = split_snapshot(&restored, source_space)?;
        require_same_subtree(
            &focused_split.root,
            &restored_split.root,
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
        let final_split = split_snapshot(&final_tree, source_space)?;
        require_same_subtree(&focused_split.root, &final_split.root, "final source tree")?;
        require_leaf_root(
            &final_tree,
            target_space,
            &target_before.root,
            "final target tree",
        )?;
        require_space(&final_tree, source_space, true, "final source Space")?;
        require_space(&final_tree, target_space, false, "final target Space")?;

        probe_log!(
            "split_container_space_move=passed windows:{} anchor:{} container:{} source:{} target:{} follow:false source_focus:none target_insert:noRetile requests:forward=1,total=2",
            windows
                .iter()
                .map(|window_id| window_id.0.to_string())
                .collect::<Vec<_>>()
                .join(","),
            anchor.0,
            focused_split.container_id,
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
    let _ = desktop.switch_space(source_space, &display.id);
    let _ = fs::remove_file(&socket);
    result.map(|_| ProbeOutcome::Passed)
}

fn spawn_split_space_daemon(
    daemon: &Path,
    window_ids: &[WindowId; 2],
    anchor: WindowId,
    target_space: spool_domain::SpaceId,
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
        .env("SPOOL_SOCKET_PATH", socket)
        .env("SPOOL_DAEMON_LOG", root.join("daemon.log"))
        .env("SPOOL_CONFIG_PATH", root.join("init.lua"))
        .env(
            "SPOOL_SYSTEM_PROBE_WINDOW_IDS",
            window_ids
                .iter()
                .map(|window_id| window_id.0.to_string())
                .collect::<Vec<_>>()
                .join(","),
        )
        .env(
            "SPOOL_SYSTEM_PROBE_TARGET_SPACE_ID",
            target_space.0.to_string(),
        )
        .env("SPOOL_SYSTEM_PROBE_TARGET_WINDOW_ID", anchor.0.to_string())
        .env("SPOOL_E2E_EMPTY_DESKTOP", "1")
        .stdin(std::process::Stdio::null())
        .stdout(output)
        .stderr(error_output)
        .spawn()
        .map_err(|error| ProbeFailure::Failed(format!("spawn split move daemon: {error}")))
}

fn rpc_data(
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

#[derive(Debug)]
struct SplitSnapshot {
    root: serde_json::Value,
    window_ids: Vec<WindowId>,
    container_id: String,
}

#[derive(Debug)]
struct LeafSnapshot {
    root: serde_json::Value,
}

fn leaf_snapshot(
    payload: &serde_json::Value,
    space: spool_domain::SpaceId,
    expected_window: WindowId,
) -> Result<LeafSnapshot, ProbeFailure> {
    let root = space_tree(payload, space).ok_or_else(|| {
        ProbeFailure::Failed(format!("Space #{} has no target tree: {payload}", space.0))
    })?;
    if root["kind"] != "leaf"
        || root["windowId"]
            .as_str()
            .and_then(|value| value.parse().ok())
            != Some(expected_window.0)
    {
        return Err(ProbeFailure::Failed(format!(
            "Space #{} target anchor is not leaf #{}: {root}",
            space.0, expected_window.0
        )));
    }
    if root["containerId"].as_str().is_none() {
        return Err(ProbeFailure::Failed(format!(
            "target anchor has no ContainerID: {root}"
        )));
    }
    Ok(LeafSnapshot { root: root.clone() })
}

fn split_snapshot(
    payload: &serde_json::Value,
    space: spool_domain::SpaceId,
) -> Result<SplitSnapshot, ProbeFailure> {
    let root = space_tree(payload, space).ok_or_else(|| {
        ProbeFailure::Failed(format!("Space #{} has no split tree: {payload}", space.0))
    })?;
    if root["kind"] != "split" {
        return Err(ProbeFailure::Failed(format!(
            "Space #{} tree root is not a split: {root}",
            space.0
        )));
    }
    let children = root["children"]
        .as_array()
        .ok_or_else(|| ProbeFailure::Failed(format!("split tree root has no children: {root}")))?;
    if children.len() != 2 || children.iter().any(|child| child["kind"] != "leaf") {
        return Err(ProbeFailure::Failed(format!(
            "expected an exact two-leaf split, got: {root}"
        )));
    }
    let window_ids = children
        .iter()
        .map(|child| {
            child["windowId"]
                .as_str()
                .and_then(|value| value.parse::<u32>().ok())
                .map(WindowId)
                .ok_or_else(|| ProbeFailure::Failed(format!("split leaf has no WindowID: {child}")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut sorted_ids = window_ids.clone();
    sorted_ids.sort_unstable();
    sorted_ids.dedup();
    if sorted_ids.len() != window_ids.len() {
        return Err(ProbeFailure::Failed(format!(
            "split leaves repeat a WindowID: {root}"
        )));
    }
    let container_id = root["containerId"]
        .as_str()
        .ok_or_else(|| ProbeFailure::Failed(format!("split root has no ContainerID: {root}")))?
        .to_string();
    Ok(SplitSnapshot {
        root: root.clone(),
        window_ids,
        container_id,
    })
}

fn require_window_set(
    actual: &[WindowId],
    expected: &[WindowId; 2],
    label: &str,
) -> Result<(), ProbeFailure> {
    let mut actual = actual.to_vec();
    let mut expected = expected.to_vec();
    actual.sort_unstable();
    expected.sort_unstable();
    if actual == expected {
        Ok(())
    } else {
        Err(ProbeFailure::Failed(format!(
            "{label} windows mismatch: expected {expected:?}, got {actual:?}"
        )))
    }
}

fn require_same_subtree(
    expected: &serde_json::Value,
    actual: &serde_json::Value,
    label: &str,
) -> Result<(), ProbeFailure> {
    if expected == actual {
        Ok(())
    } else {
        Err(ProbeFailure::Failed(format!(
            "{label} retiled or changed the split subtree: expected {expected}, got {actual}"
        )))
    }
}

fn without_focus(node: &serde_json::Value) -> serde_json::Value {
    let mut node = node.clone();
    if let Some(object) = node.as_object_mut() {
        object.remove("focused");
    }
    node
}

fn require_split_inserted_without_retile(
    payload: &serde_json::Value,
    space: spool_domain::SpaceId,
    target_before: &serde_json::Value,
    incoming_split: &serde_json::Value,
) -> Result<(), ProbeFailure> {
    let root = space_tree(payload, space).ok_or_else(|| {
        ProbeFailure::Failed(format!(
            "Space #{} has no target tree after move: {payload}",
            space.0
        ))
    })?;
    let Some(children) = root["children"].as_array() else {
        return Err(ProbeFailure::Failed(format!(
            "target tree root is not the expected split: {root}"
        )));
    };
    if root["kind"] != "split"
        || root["ratios"] != serde_json::json!([0.5, 0.5])
        || children.len() != 2
    {
        return Err(ProbeFailure::Failed(format!(
            "target did not accept a 50/50 sibling split: {root}"
        )));
    }
    if without_focus(&children[0]) != without_focus(target_before) {
        return Err(ProbeFailure::Failed(format!(
            "target move retiled the existing target subtree: before={target_before} after={}",
            children[0]
        )));
    }
    if children[1] != *incoming_split {
        return Err(ProbeFailure::Failed(format!(
            "target move changed the incoming split subtree: expected={incoming_split} actual={}",
            children[1]
        )));
    }
    Ok(())
}

fn require_leaf_root(
    payload: &serde_json::Value,
    space: spool_domain::SpaceId,
    expected: &serde_json::Value,
    label: &str,
) -> Result<(), ProbeFailure> {
    let actual = space_tree(payload, space)
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} has no target tree: {payload}")))?;
    if actual == expected {
        Ok(())
    } else {
        Err(ProbeFailure::Failed(format!(
            "{label} did not restore the original target leaf: expected={expected} actual={actual}"
        )))
    }
}

fn space_entry(
    payload: &serde_json::Value,
    space: spool_domain::SpaceId,
) -> Option<&serde_json::Value> {
    payload["spaces"].as_array()?.iter().find(|entry| {
        entry["spaceId"]
            .as_str()
            .and_then(|value| value.parse().ok())
            == Some(space.0)
    })
}

fn space_tree(
    payload: &serde_json::Value,
    space: spool_domain::SpaceId,
) -> Option<&serde_json::Value> {
    space_entry(payload, space)?
        .get("tree")
        .filter(|tree| !tree.is_null())
}

fn require_space(
    payload: &serde_json::Value,
    space: spool_domain::SpaceId,
    current: bool,
    label: &str,
) -> Result<(), ProbeFailure> {
    let entry = space_entry(payload, space)
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} is not initialized: {payload}")))?;
    if entry["current"] == current {
        Ok(())
    } else {
        Err(ProbeFailure::Failed(format!(
            "{label} current flag was not {current}: {entry}"
        )))
    }
}

fn require_empty_space(
    payload: &serde_json::Value,
    space: spool_domain::SpaceId,
    label: &str,
) -> Result<(), ProbeFailure> {
    if space_tree(payload, space).is_none() {
        return Ok(());
    }
    Err(ProbeFailure::Failed(format!(
        "{label} must not contain a Container Tree: {payload}"
    )))
}

fn wait_for_moved_membership(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    source: spool_domain::SpaceId,
    target: spool_domain::SpaceId,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let memberships = window_ids
            .iter()
            .map(|window_id| {
                desktop.spaces_of_window(*window_id).map_err(|error| {
                    ProbeFailure::Failed(format!(
                        "window #{} Space membership: {error}",
                        window_id.0
                    ))
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        if memberships.iter().all(|spaces| {
            spaces
                .as_ref()
                .is_some_and(|spaces| spaces.contains(&target) && !spaces.contains(&source))
        }) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "batch membership did not move from Space #{} to #{}: {memberships:?}",
                source.0, target.0
            )));
        }
        pump_main_loop(Duration::from_millis(50));
    }
}

fn wait_for_active_space(
    desktop: &SystemDesktop,
    expected: spool_domain::SpaceId,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let active = desktop
            .active_space()
            .map_err(|error| ProbeFailure::Failed(format!("active Space readback: {error}")))?;
        if active == Some(expected) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "active Space did not become #{}; last observed {active:?}",
                expected.0
            )));
        }
        pump_main_loop(Duration::from_millis(50));
    }
}

fn wait_for_rpc_count(
    log_path: &Path,
    method: &str,
    expected: usize,
    timeout: Duration,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + timeout;
    loop {
        let log = fs::read_to_string(log_path)
            .map_err(|error| format!("read daemon log {}: {error}", log_path.display()))?;
        let count = received_rpc_count(&log, method);
        if count == expected {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "daemon observed {count} {method} requests, expected {expected}: {log}"
            )));
        }
        thread::sleep(Duration::from_millis(25));
    }
}

fn received_rpc_count(log: &str, method: &str) -> usize {
    log.lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| {
            let fields = event.get("fields").unwrap_or(event);
            event["stage"] == "rpc_received" && fields["method"].as_str() == Some(method)
        })
        .count()
}

fn restore_window_membership_if_needed(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    source: spool_domain::SpaceId,
) {
    let needs_restore = window_ids.iter().any(|window_id| {
        desktop
            .spaces_of_window(*window_id)
            .ok()
            .flatten()
            .is_none_or(|spaces| !spaces.contains(&source))
    });
    if needs_restore {
        let _ = desktop.move_windows_to_space(window_ids, source);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_snapshot_keeps_the_exact_two_window_subtree() {
        let payload = serde_json::json!({
            "spaces": [{
                "spaceId": "7",
                "current": true,
                "tree": {
                    "containerId": "t:9",
                    "kind": "split",
                    "orientation": "horizontal",
                    "ratios": [0.5, 0.5],
                    "focused": true,
                    "children": [
                        {"containerId": "t:1", "kind": "leaf", "windowId": "11", "focused": false},
                        {"containerId": "t:2", "kind": "leaf", "windowId": "12", "focused": false}
                    ]
                }
            }]
        });

        let snapshot = split_snapshot(&payload, spool_domain::SpaceId(7)).unwrap();
        assert_eq!(snapshot.window_ids, vec![WindowId(11), WindowId(12)]);
        assert_eq!(snapshot.root["containerId"], "t:9");
    }

    #[test]
    fn split_snapshot_rejects_a_retiled_sibling_tree() {
        let payload = serde_json::json!({
            "spaces": [{
                "spaceId": "7",
                "tree": {
                    "containerId": "t:9",
                    "kind": "split",
                    "children": [
                        {"containerId": "t:1", "kind": "leaf", "windowId": "11"},
                        {"containerId": "t:8", "kind": "split", "children": [
                            {"containerId": "t:2", "kind": "leaf", "windowId": "12"},
                            {"containerId": "t:3", "kind": "leaf", "windowId": "13"}
                        ]}
                    ]
                }
            }]
        });

        assert!(split_snapshot(&payload, spool_domain::SpaceId(7)).is_err());
    }

    #[test]
    fn target_insertion_preserves_the_existing_leaf_and_incoming_split() {
        let target_before = serde_json::json!({
            "containerId": "t:3",
            "kind": "leaf",
            "windowId": "13",
            "focused": true
        });
        let incoming = serde_json::json!({
            "containerId": "t:9",
            "kind": "split",
            "orientation": "horizontal",
            "ratios": [0.5, 0.5],
            "focused": true,
            "children": [
                {"containerId": "t:1", "kind": "leaf", "windowId": "11", "focused": false},
                {"containerId": "t:2", "kind": "leaf", "windowId": "12", "focused": false}
            ]
        });
        let payload = serde_json::json!({
            "spaces": [{
                "spaceId": "8",
                "tree": {
                    "containerId": "t:10",
                    "kind": "split",
                    "ratios": [0.5, 0.5],
                    "focused": false,
                    "children": [
                        {"containerId": "t:3", "kind": "leaf", "windowId": "13", "focused": false},
                        incoming
                    ]
                }
            }]
        });

        require_split_inserted_without_retile(
            &payload,
            spool_domain::SpaceId(8),
            &target_before,
            &serde_json::json!({
                "containerId": "t:9",
                "kind": "split",
                "orientation": "horizontal",
                "ratios": [0.5, 0.5],
                "focused": true,
                "children": [
                    {"containerId": "t:1", "kind": "leaf", "windowId": "11", "focused": false},
                    {"containerId": "t:2", "kind": "leaf", "windowId": "12", "focused": false}
                ]
            }),
        )
        .unwrap();
    }

    #[test]
    fn received_rpc_count_reads_nested_daemon_log_fields() {
        let log = concat!(
            r#"{"stage":"rpc_received","fields":{"method":"tree"}}"#,
            "\n",
            r#"{"stage":"rpc_received","fields":{"method":"moveContainerToSpace"}}"#,
            "\n",
            r#"{"stage":"rpc_answered","fields":{"method":"moveContainerToSpace"}}"#,
            "\n",
        );

        assert_eq!(received_rpc_count(log, "moveContainerToSpace"), 1);
    }
}
